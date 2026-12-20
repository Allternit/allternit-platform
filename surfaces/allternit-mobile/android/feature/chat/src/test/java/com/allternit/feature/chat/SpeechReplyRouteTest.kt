package com.allternit.feature.chat

import com.allternit.feature.chat.voice.VoiceRoute
import com.allternit.feature.chat.voice.VoiceRouter
import org.junit.Assert.assertEquals
import org.junit.Test

class SpeechReplyRouteTest {
    @Test fun repliesOnlyNeverFallsThroughToPaidListening() {
        assertEquals(listOf(VoiceRoute.OpenAIReplies, VoiceRoute.Device, VoiceRoute.Legacy),
            VoiceRouter.candidates("openai-tts", false))
        assertEquals(listOf(VoiceRoute.Legacy), VoiceRouter.candidates("openai-tts", true))
        assertEquals(listOf(VoiceRoute.Device, VoiceRoute.Legacy), VoiceRouter.candidates("auto", false))
    }
}
