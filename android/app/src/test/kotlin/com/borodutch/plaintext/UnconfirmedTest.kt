package com.borodutch.plaintext

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class UnconfirmedTest {
    @Test
    fun restricted() {
        val none = emptySet<String>()
        // First run: nothing to protect.
        assertFalse(Model.isRestricted(emptyList(), emptyList(), none))
        // Locked with the owner's account on the phone: an account added now is marked.
        assertTrue(Model.isRestricted(listOf("a"), emptyList(), none))
        // Only the account added from the lock screen is open.
        assertTrue(Model.isRestricted(listOf("a", "x"), listOf("x"), setOf("x")))
        // The owner's account open alongside it, or alone.
        assertFalse(Model.isRestricted(listOf("a", "x"), listOf("a", "x"), setOf("x")))
        assertFalse(Model.isRestricted(listOf("a", "x"), listOf("a"), setOf("x")))
        // Only marked accounts left on the phone: nothing to confirm them against.
        assertFalse(Model.isRestricted(listOf("x"), listOf("x"), setOf("x")))
    }

    @Test
    fun confirmed() {
        // Open beside the owner's account: confirmed.
        assertEquals(listOf("x"), Model.toConfirm(listOf("a", "x"), setOf("x"), null))
        // Still on its Kit step: not yet, even with the owner's account open.
        assertEquals(emptyList<String>(), Model.toConfirm(listOf("a", "x"), setOf("x"), "x"))
        assertEquals(listOf("y"), Model.toConfirm(listOf("a", "x", "y"), setOf("x", "y"), "x"))
    }
}
