package com.borodutch.plaintext

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.plaintext_ffi.PersonGroup
import uniffi.plaintext_ffi.PersonRow
import uniffi.plaintext_ffi.PersonVault
import uniffi.plaintext_ffi.Role
import uniffi.plaintext_ffi.Seat
import uniffi.plaintext_ffi.TeamMemberInfo

class PeopleTest {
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
        // So does the one Add people buys.
        assertEquals(Seat.BUY, seatHere(Seat.BUY, canPay = true))
        assertEquals(Seat.FULL, seatHere(Seat.BUY, canPay = false))
        assertEquals(Seat.FREE, seatHere(Seat.FREE, canPay = false))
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
        // Unit tests have no resources, so t() gives the English key with {n} filled, not its plural form.
        assertEquals("3 seats paid for", seatsText(3, 3))
        assertEquals("0 seats paid for (3 asked for)", seatsText(0, 3))
    }

    @Test
    fun about() {
        val vault = PersonVault("1", "Work", Role.READER, null, true)
        val bob = PersonRow("bob", PersonGroup.OTHER, false, false, null, false, false, null, listOf(vault, vault.copy(id = "2", role = null)))
        assertEquals("1 vaults", aboutPerson(bob, full = false))
        assertEquals("", aboutPerson(bob, full = true))
        assertEquals("Admin · disabled", aboutPerson(bob.copy(admin = true, disabled = true, group = PersonGroup.DISABLED), full = true))
        val member = bob.copy(vaults = emptyList(), group = PersonGroup.TEAM, member = TeamMemberInfo("bob", 1_700_000_000uL, null, false, false, false))
        assertEquals("Never signed in · No seat", aboutPerson(member, full = false))
        assertTrue(aboutPerson(member, full = true).startsWith("Joined "))
        assertEquals("Agent of alice", aboutPerson(bob.copy(isAgent = true, owner = "alice"), full = false))
    }
}
