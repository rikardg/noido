package io.github.rikardg.noido

import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.xmlpull.v1.XmlPullParser

@RunWith(RobolectricTestRunner::class)
class BackupTest {
    /** Android goes through each by itself: "root" doesn't have the others in it. */
    private val all = setOf("root", "file", "database", "sharedpref", "external") +
        setOf("device_root", "device_file", "device_database", "device_sharedpref")

    @Test
    fun nothingLeavesTheDevice() {
        val rules = RuntimeEnvironment.getApplication().resources.getXml(R.xml.data_extraction_rules)
        val excluded = mutableMapOf<String, Set<String>>()
        var section = ""
        while (rules.next() != XmlPullParser.END_DOCUMENT) {
            if (rules.eventType != XmlPullParser.START_TAG) continue
            when (rules.name) {
                "exclude" -> excluded[section] =
                    excluded[section].orEmpty() + rules.getAttributeValue(null, "domain")
                else -> section = rules.name
            }
        }
        assertEquals(mapOf("cloud-backup" to all, "device-transfer" to all), excluded)
    }
}
