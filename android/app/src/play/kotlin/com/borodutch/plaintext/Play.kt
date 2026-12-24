package com.borodutch.plaintext

import android.app.Activity
import com.android.billingclient.api.BillingClient
import com.android.billingclient.api.BillingClient.BillingResponseCode
import com.android.billingclient.api.BillingClient.ProductType
import com.android.billingclient.api.BillingClientStateListener
import com.android.billingclient.api.BillingFlowParams
import com.android.billingclient.api.BillingResult
import com.android.billingclient.api.PendingPurchasesParams
import com.android.billingclient.api.ProductDetails
import com.android.billingclient.api.Purchase
import com.android.billingclient.api.PurchasesUpdatedListener
import com.android.billingclient.api.QueryProductDetailsParams
import com.android.billingclient.api.QueryPurchasesParams
import com.google.android.play.core.review.ReviewManagerFactory
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.launch
import kotlin.coroutines.resume
import kotlinx.coroutines.suspendCancellableCoroutine

/**
 * Google Play's billing (DESIGN "Plans"), only in an app Google Play installed, which may not link out to pay
 * ([linksOut]). A plan is bought with the account's id as `obfuscatedAccountId`, and each purchase goes to that
 * account's server, which checks it with Google Play and acknowledges it.
 */
class Play(private val model: Model) : PurchasesUpdatedListener {
    /** One of a product's base plans, priced by Google Play: "$0.99", billed every [period] (ISO 8601, "P1M"). */
    data class Offer(val details: ProductDetails, val token: String, val price: String, val period: String, val micros: Long) {
        /** "Subscribe for $0.99 a month", "Subscribe for $2.49 every 3 months". */
        val title: String get() {
            val p = "price" to price
            val m = Regex("P(\\d+)([DWMY])").matchEntire(period) ?: return t("Subscribe for {price}", p)
            val n = m.groupValues[1].toInt()
            val one = n == 1
            return when (m.groupValues[2]) {
                "D" -> if (one) t("Subscribe for {price} a day", p) else t("Subscribe for {price} every {n} days", p, "n" to n)
                "W" -> if (one) t("Subscribe for {price} a week", p) else t("Subscribe for {price} every {n} weeks", p, "n" to n)
                "M" -> if (one) t("Subscribe for {price} a month", p) else t("Subscribe for {price} every {n} months", p, "n" to n)
                else -> if (one) t("Subscribe for {price} a year", p) else t("Subscribe for {price} every {n} years", p, "n" to n)
            }
        }
    }

    private val client = BillingClient.newBuilder(model.context)
        .setListener(this)
        .enablePendingPurchases(PendingPurchasesParams.newBuilder().enableOneTimeProducts().build())
        .enableAutoServiceReconnection()
        .build()

    /** The first connection to Google Play's billing; a failed one is tried again next time it's needed. */
    private var connected: CompletableDeferred<Boolean>? = null

    private suspend fun ready(): Boolean {
        val c = connected ?: CompletableDeferred<Boolean>().also { d ->
            connected = d
            client.startConnection(object : BillingClientStateListener {
                override fun onBillingSetupFinished(r: BillingResult) { d.complete(r.responseCode == BillingResponseCode.OK) }
                override fun onBillingServiceDisconnected() { d.complete(false) }
            })
        }
        return c.await().also { if (!it && connected === c) connected = null }
    }

    /** The base plans of [products] (`PlanInfo.play`) as Google Play sells them here; none if it can't. */
    suspend fun offers(products: List<String>): List<Offer> {
        if (products.isEmpty() || !ready()) return emptyList()
        val params = QueryProductDetailsParams.newBuilder().setProductList(products.map {
            QueryProductDetailsParams.Product.newBuilder().setProductId(it).setProductType(ProductType.SUBS).build()
        }).build()
        val details = suspendCancellableCoroutine { c ->
            client.queryProductDetailsAsync(params) { r, res -> c.resume(if (r.responseCode == BillingResponseCode.OK) res.productDetailsList else emptyList()) }
        }
        return details.flatMap { d ->
            d.subscriptionOfferDetails.orEmpty().filter { it.offerId == null }.mapNotNull { o ->
                val phase = o.pricingPhases.pricingPhaseList.lastOrNull() ?: return@mapNotNull null
                Offer(d, o.offerToken, phase.formattedPrice, phase.billingPeriod, phase.priceAmountMicros)
            }
        }.sortedBy { it.micros }
    }

    /**
     * Google Play's purchase sheet for [offer], bought for the account whose `PlanInfo.buyer` is [buyer]. A Google
     * account whose subscription already pays for a Plaintext account can't buy a second one: for this account its
     * purchase goes to the server again, for another one the person hears why nothing happens.
     */
    suspend fun buy(activity: Activity, offer: Offer, buyer: String) {
        // What the server sells may have changed since the last sync (bought on another device or store): ask again.
        // The plan is read before the vaults sync, so a push held back (over quota, say) still refreshes it; offline,
        // the last one stands.
        val id = model.accounts.firstOrNull { it.plan?.buyer == buyer }?.id ?: return
        runCatching { model.call { it.sync(id) } }
        model.reload()
        if (model.accounts.firstOrNull { it.id == id }?.plan?.play?.contains(offer.details.productId) != true) {
            model.say(t("This account already has a subscription, or one is waiting on a payment. Its plan is shown above."))
            return
        }
        val owned = purchases()
        if (owned == null) { model.say(t("Google Play isn't answering right now. Try again in a moment.")); return }
        val mine = owned.filter { it.accountIdentifiers?.obfuscatedAccountId == buyer }
        if (mine.isNotEmpty()) { hand(mine, loud = true); return }
        if (owned.any { it.accountIdentifiers?.obfuscatedAccountId == null }) {
            model.say(t("This Google account already has a Plaintext subscription. Manage it in Google Play's subscriptions, or buy with another Google account."))
            return
        }
        if (owned.isNotEmpty()) {
            model.say(t("This Google account already pays for another Plaintext account. Cancel that subscription under Manage subscription in that account first, or buy with another Google account."))
            return
        }
        val params = BillingFlowParams.newBuilder()
            .setProductDetailsParamsList(listOf(BillingFlowParams.ProductDetailsParams.newBuilder().setProductDetails(offer.details).setOfferToken(offer.token).build()))
            .setObfuscatedAccountId(buyer)
            .build()
        val r = client.launchBillingFlow(activity, params)
        if (r.responseCode != BillingResponseCode.OK && r.responseCode != BillingResponseCode.USER_CANCELED) model.say(t("Google Play couldn't open its purchase sheet. Try again in a moment."))
    }

    // The library may call back off the main thread: Compose state is only touched from the model's scope.
    override fun onPurchasesUpdated(r: BillingResult, purchases: List<Purchase>?) {
        model.scope.launch {
            when (r.responseCode) {
                BillingResponseCode.OK -> hand(purchases.orEmpty(), loud = true)
                BillingResponseCode.USER_CANCELED -> {}
                BillingResponseCode.ITEM_ALREADY_OWNED -> model.say(t("This Google account already has a Plaintext subscription. Open Settings → your account again once it has synced, or manage it in Google Play."))
                else -> model.say(t("Google Play couldn't finish the purchase. Nothing was charged; try again in a moment."))
            }
        }
    }

    /** This app's subscriptions Google Play knows of, still paying or retrying; `null` if it couldn't say. */
    private suspend fun purchases(): List<Purchase>? {
        if (!ready()) return null
        val params = QueryPurchasesParams.newBuilder().setProductType(ProductType.SUBS).build()
        return suspendCancellableCoroutine { c ->
            client.queryPurchasesAsync(params) { r, list -> c.resume(if (r.responseCode == BillingResponseCode.OK) list else null) }
        }
    }

    /**
     * Purchases Google Play hasn't seen acknowledged yet (the server does that), handed to their accounts' servers
     * again, quietly: the app may have closed, gone offline or been locked before the server heard of one. Runs
     * after each sync.
     */
    fun resend() {
        model.scope.launch { hand(purchases().orEmpty().filter { !it.isAcknowledged }, loud = false) }
    }

    /** Google Play's own rating dialog, if [ready] once it answers (or doesn't: false); Google Play decides whether it shows, and never says. */
    fun askToRate(activity: Activity, ready: (Boolean) -> Boolean) {
        val reviews = ReviewManagerFactory.create(activity)
        reviews.requestReviewFlow().addOnCompleteListener { if (ready(it.isSuccessful)) reviews.launchReviewFlow(activity, it.result) }
    }

    /**
     * Each purchase to the server of the unlocked account it was bought for; a locked one's waits for [resend].
     * [loud]: one just made, whose progress and failure the person sees.
     */
    private fun hand(purchases: List<Purchase>, loud: Boolean) {
        for (p in purchases) {
            if (p.purchaseState == Purchase.PurchaseState.UNSPECIFIED_STATE) continue
            val buyer = p.accountIdentifiers?.obfuscatedAccountId ?: continue
            val account = model.accounts.firstOrNull { it.plan?.buyer == buyer } ?: continue
            val send = suspend {
                model.call { it.buyPlay(account.id, p.purchaseToken) }
                model.reload()
            }
            if (!loud) { model.scope.launch { runCatching { send() } }; continue }
            model.track("play/${p.purchaseToken}") {
                try {
                    send()
                    if (p.purchaseState == Purchase.PurchaseState.PENDING) model.flash(t("Google Play is waiting for the payment. The plan starts once it's paid"))
                } catch (e: Exception) {
                    model.show(e, t("Google Play has the purchase, and the app sends it to your server again with each sync."))
                }
            }
        }
    }
}
