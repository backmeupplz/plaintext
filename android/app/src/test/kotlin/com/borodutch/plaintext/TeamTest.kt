package com.borodutch.plaintext

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TeamTest {
    @Test
    fun payGate() {
        val stripe = "https://checkout.stripe.com/c/pay/x"
        assertEquals(stripe, payLink(stripe, canPay = true))
        // Installed by Google Play: nothing that says where or how to buy.
        assertNull(payLink(stripe, canPay = false))
        assertNull(payLink("http://checkout.stripe.com/x", canPay = true))
        assertNull(payLink(null, canPay = true))
        // Seats charge the owner's card once their own subscription pays.
        assertTrue(seatsOffered(paid = true, bought = true, canPay = true))
        assertFalse(seatsOffered(paid = true, bought = true, canPay = false))
        assertTrue(seatsOffered(paid = false, bought = true, canPay = false))
        assertTrue(seatsOffered(paid = true, bought = false, canPay = false))
    }

    @Test
    fun alreadyOut() {
        assertTrue(notInTeam(Exception("they aren't in the team")))
        assertTrue(notInTeam(Exception("they aren’t in the team")))
        assertFalse(notInTeam(Exception("they're in the team already")))
        assertFalse(notInTeam(Exception()))
    }

    @Test
    fun seats() {
        assertEquals("1 seat paid for", seatsText(1, 1))
        assertEquals("0 seats paid for (3 asked for)", seatsText(0, 3))
        assertEquals("not paid for yet", paidText(null, false))
    }
}
