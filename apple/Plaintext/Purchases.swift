import StoreKit
import SwiftUI

/// The App Store's subscriptions are sold in the App Store's builds only. The Developer ID build (`apple/release.sh
/// --direct`, compiled with `DIRECT`) is downloaded from outside it, where StoreKit can't sell, so it pays through the
/// server's own checkout (Stripe), wherever the person is.
#if DIRECT
let sellsInApp = false
#else
let sellsInApp = true
#endif

/// Whether the app may link to paying outside it: always outside the App Store, and in it only on its US storefront.
func mayLinkOut() async -> Bool {
    guard sellsInApp else { return true }
    return await Storefront.current?.countryCode == "USA"
}

/// The App Store's subscriptions (DESIGN "Plans"). A plan is bought with the account's id as
/// `appAccountToken`, and each transaction goes to that account's server, which checks Apple's
/// signature. A transaction is finished only once its server has it, so one that came while the
/// account was locked or offline is sent again with the next sync (`resend`).
@MainActor
enum Purchases {
    private static var listening: Task<Void, Never>?

    /// From launch on: renewals, Ask to Buy approvals, purchases on other devices, refunds.
    static func listen(_ model: AppModel) {
        guard sellsInApp, listening == nil else { return }
        listening = Task { for await v in StoreKit.Transaction.updates { await hand(model, v, loud: false) } }
    }

    /// Transactions not finished yet, sent again, quietly. Runs after each sync.
    static func resend(_ model: AppModel) async {
        guard sellsInApp else { return }
        for await v in StoreKit.Transaction.unfinished { await hand(model, v, loud: false) }
    }

    /// `ids` (`PlanInfo.apple`) as the App Store sells them here, cheapest first; none if it can't.
    static func products(_ ids: [String]) async -> [Product] {
        ((try? await Product.products(for: ids)) ?? []).sorted { $0.price < $1.price }
    }

    /// Buys `product` for the account of `plan`. An Apple Account whose subscription already pays
    /// for a Plaintext account can't buy a second one (the App Store would only change the plan
    /// of that subscription): for this account it goes to the server again, for another one the
    /// person hears why nothing happens.
    static func buy(_ model: AppModel, _ product: Product, for plan: PlanInfo) async {
        guard let mine = UUID(uuidString: plan.appAccountToken),
              let id = model.accounts.first(where: { $0.plan?.appAccountToken == plan.appAccountToken })?.id else { return }
        // What the server sells may have changed since the last sync (bought on another device or store): ask again.
        // The plan is read before the vaults sync, so a push held back (over quota, say) still refreshes it; offline,
        // the last one stands.
        _ = try? await model.call { try $0.sync(account: id) }
        model.reload()
        guard model.accounts.first(where: { $0.id == id })?.plan?.apple.contains(product.id) == true else {
            model.banner = "This account already has a subscription, or one is waiting on a payment. Its plan is shown above."
            return
        }
        for await v in StoreKit.Transaction.currentEntitlements {
            guard case .verified(let t) = v, plan.apple.contains(t.productID) else { continue }
            if t.appAccountToken.map(token) == plan.appAccountToken {
                await hand(model, v, loud: true)
            } else if t.appAccountToken == nil {
                model.banner = "This Apple Account already has a Plaintext subscription. Manage it in the App Store's subscriptions, or buy with another Apple Account."
            } else {
                model.banner = "This Apple Account already pays for another Plaintext account. Cancel that subscription under Manage subscription in that account first, or buy with another Apple Account."
            }
            return
        }
        do {
            switch try await product.purchase(options: [.appAccountToken(mine)]) {
            case .success(.unverified):
                model.banner = "The App Store couldn't confirm this purchase. If you were charged, use Restore Purchases."
            case .success(let v): await hand(model, v, loud: true)
            case .pending: model.flash("Waiting for approval. The plan starts once the purchase goes through", icon: "hourglass")
            case .userCancelled: break
            @unknown default: break
            }
        } catch { model.show(error) }
    }

    /// Restore Purchases: the App Store's latest, and this account's subscription in it sent to its server.
    static func restore(_ model: AppModel, for plan: PlanInfo) async {
        do { try await AppStore.sync() } catch {
            if case StoreKitError.userCancelled = error { return }
            model.show(error)
            return
        }
        var found = false
        for await v in StoreKit.Transaction.currentEntitlements {
            guard case .verified(let t) = v, t.appAccountToken.map(token) == plan.appAccountToken else { continue }
            found = true
            await hand(model, v, loud: true)
        }
        if !found { model.banner = "This Apple Account has no App Store subscription for this Plaintext account." }
    }

    /// A transaction to the server of the unlocked account it was bought for, then finished. One
    /// the server refuses for good (another account's, say) is finished too, so it doesn't come
    /// back with every sync; Restore Purchases can still send it. `loud`: one the person just
    /// bought or restored, whose failure they see.
    private static func hand(_ model: AppModel, _ v: VerificationResult<StoreKit.Transaction>, loud: Bool) async {
        guard case .verified(let t) = v, let buyer = t.appAccountToken.map(token),
              let account = model.accounts.first(where: { $0.plan?.appAccountToken == buyer }) else { return }
        do {
            try await model.call { try $0.buyApple(account: account.id, transaction: v.jwsRepresentation) }
            await t.finish()
            model.reload()
        } catch {
            // Refused for good (`buy_apple`): finished, and Restore Purchases can still send it.
            let refused: Bool
            if case PlaintextError.Invalid = error { refused = true } else { refused = false }
            if refused { await t.finish() }
            guard loud else { return }
            model.show(error)
            if !refused, let b = model.banner { model.banner = b + " The App Store has the purchase, and the app sends it to your server again with each sync." }
        }
    }

    /// How `api::app_account_token` writes it.
    private static func token(_ u: UUID) -> String { u.uuidString.lowercased() }
}

/// Subscribe buttons for the App Store's plans, and Restore Purchases.
struct AppStoreRows: View {
    @EnvironmentObject var model: AppModel
    let plan: PlanInfo
    @State private var products: [Product]?

    var body: some View {
        Group {
            ForEach(products ?? [], id: \.id) { p in
                Button { Task { await Purchases.buy(model, p, for: plan) } } label: {
                    Label("Subscribe for \(p.displayPrice) \(per(p.subscription?.subscriptionPeriod))", systemImage: "creditcard")
                }
            }
            if products?.isEmpty == true {
                Text("The App Store can't sell the plan right now. Try again later.").foregroundStyle(Palette.muted)
            }
            Button { Task { await Purchases.restore(model, for: plan) } } label: { Label("Restore Purchases", systemImage: "arrow.clockwise") }
            // App Review wants the terms and privacy policy beside a subscription (guideline 3.1.2).
            Text("Plaintext Cloud renews automatically until you cancel it. [Terms of Use](https://getplaintext.org/terms/) · [Privacy Policy](https://getplaintext.org/privacy/)")
                .font(.footnote).foregroundStyle(Palette.muted)
        }
        .task(id: plan.apple) { products = await Purchases.products(plan.apple) }
    }

    /// "a month", "3 months".
    private func per(_ p: Product.SubscriptionPeriod?) -> String {
        guard let p else { return "" }
        let unit = switch p.unit {
        case .day: "day"
        case .week: "week"
        case .month: "month"
        case .year: "year"
        @unknown default: "period"
        }
        return p.value == 1 ? "a \(unit)" : "\(p.value) \(unit)s"
    }
}
