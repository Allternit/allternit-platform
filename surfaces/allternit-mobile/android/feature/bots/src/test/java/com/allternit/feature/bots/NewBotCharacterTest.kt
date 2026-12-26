package com.allternit.feature.bots

import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Test

/** The pool and the pick against contracts/new-bot-character.json. */
class NewBotCharacterTest {
    private val contract: JsonObject by lazy {
        val file = generateSequence(File(System.getProperty("user.dir")!!).absoluteFile) { it.parentFile }
            .map { File(it, "contracts/new-bot-character.json") }.first { it.isFile }
        Json.parseToJsonElement(file.readText()) as JsonObject
    }

    private fun rows(key: String) = (contract.getValue(key) as JsonArray).map { it as JsonObject }
    private fun JsonObject.text(key: String) = (get(key) as? JsonPrimitive)?.content

    @Test fun poolMatchesContract() {
        val pool = rows("pool")
        assertEquals(pool.map { it.text("id") }, NewBotCharacter.pool)
        assertEquals(pool.map { it.text("sheetUrl") }, NewBotCharacter.pool.map(NewBotCharacter::sheet))
    }

    @Test fun contractCases() {
        for (case in rows("cases")) {
            val worn = (case.getValue("worn") as JsonArray).map { (it as JsonPrimitive).content }
            assertEquals(case.text("name"), NewBotCharacter.sheet(case.text("expect")!!), NewBotCharacter.pick(worn, case.text("preferred")))
        }
    }
}
