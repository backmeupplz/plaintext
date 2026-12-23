package com.borodutch.plaintext

import java.util.Locale
import org.junit.Assert.assertEquals
import org.junit.Test

class DatesTest {
    /** What the core reads the format from (core::dates tests the rest): the region's own order, never the app's language. */
    @Test
    fun sampleOfTheRegion() {
        assertEquals("22/11/2033", dateSample(Locale.UK))
        assertEquals("11/22/33", dateSample(Locale.US))
        assertEquals("22.11.33", dateSample(Locale.GERMANY))
        assertEquals("2033/11/22", dateSample(Locale.JAPAN))
    }
}
