package com.borodutch.plaintext

import org.junit.Assert.assertEquals
import org.junit.Test

class TagsTest {
    /** Types [text] a character at a time: the field shows just that, and the item gets its tags. */
    @Test
    fun staysAsTyped() {
        for (text in listOf("Work,home", "Work, home", "Family trips, ", ",", "")) {
            var typed = ""
            var tags = listOf<String>()
            for (c in text) {
                typed = tagsText(typed, tags) + c
                tags = splitTags(typed)
                assertEquals(typed, tagsText(typed, tags))
            }
            assertEquals(text, tagsText(typed, tags))
        }
        assertEquals(listOf("Work", "Family trips"), splitTags("Work,  Family trips"))
    }

    /** Tags that came from elsewhere (an item opened, a template) show with their own text. */
    @Test
    fun othersTagsShow() = assertEquals("Work, home", tagsText("Wor", listOf("Work", "home")))
}
