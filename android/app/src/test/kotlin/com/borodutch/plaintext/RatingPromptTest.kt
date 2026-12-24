package com.borodutch.plaintext

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RatingPromptTest {
    @Test
    fun due() {
        val day = 86_400_000L
        val now = 1000 * day
        assertTrue(RatingPrompt.due(now, first = now - 7 * day, last = 0, items = 10))
        assertFalse(RatingPrompt.due(now, first = now - 7 * day + 1, last = 0, items = 10))
        assertFalse(RatingPrompt.due(now, first = now - 7 * day, last = 0, items = 9))
        assertFalse(RatingPrompt.due(now, first = 0, last = now - 119 * day, items = 500))
        assertTrue(RatingPrompt.due(now, first = 0, last = now - 120 * day, items = 500))
    }
}
