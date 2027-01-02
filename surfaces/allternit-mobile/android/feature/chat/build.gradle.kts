// :feature:chat — the native chat screen (handoffs/android-native-2026-11-18, wave A).
// ChatScreen + ChatViewModel, a port of iOS Features/Chat: send and stream a turn, history,
// abort, edit-resend, the message cards, permission asks and the no-computer state.
// :feature:shell depends on it; only :app's nativeapp flavor ships it.
import groovy.json.JsonSlurper
import java.security.MessageDigest

plugins {
    alias(libs.plugins.android.library)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
    // EvalBackend's @Serializable models (eval loop test cases).
    alias(libs.plugins.kotlin.serialization)
}

// sherpa-onnx's Android AAR (version in gradle/libs.versions.toml, repository in settings.gradle.kts).
val sherpaOnnxAar = "com.k2fsa.sherpa.onnx:sherpa-onnx:${libs.versions.sherpaOnnx.get()}@aar"

// THE TINYASR PIN. The sha256 of the PUBLISHED AAR, from
// https://runtime.allternit.com/tinyasr-ffi/v<version>/SHA256SUMS (uploaded by .github/workflows/tinyasr-artifacts.yml;
// version in gradle/libs.versions.toml). A build on your own machine can have other bytes: never pin its sha256.
// Empty: use the AAR built from this checkout by scripts/build-tinyasr-artifacts.sh. Gradle never builds it, and
// scripts/android-check.sh does; run that script again after a change in services/voice/tinyasr-ffi.
val tinyAsrSha256 = ""

// Two module groups, one repository each (settings.gradle.kts), so neither kind of AAR can stand in for the other.
val tinyAsrGroup = if (tinyAsrSha256.isEmpty()) "com.allternit.tinyasr.local" else "com.allternit.tinyasr"
val tinyAsrAar = "$tinyAsrGroup:tinyasr-ffi:${libs.versions.tinyAsr.get()}@aar"
val platformRepo: File = rootDir.resolve("../../..").normalize()
val tinyAsrBuilt: File = platformRepo.resolve("target/tinyasr-artifacts/tinyasr-ffi-${libs.versions.tinyAsr.get()}.aar")
val tinyAsrAvailable = tinyAsrSha256.isNotEmpty() || tinyAsrBuilt.isFile

// What the catalog's `light` listening selection is. TinyASR runs only when it says "tinyasr", so changing
// contracts/speech/catalog.json switches this app too.
val speechCatalog = rootProject.layout.projectDirectory.file("../../../contracts/speech/catalog.json")
val lightStt: String = providers.fileContents(speechCatalog).asText.map { text ->
    val selections = (JsonSlurper().parseText(text) as Map<*, *>)["localSttSelections"] as Map<*, *>
    selections["light"] as String
}.get()

android {
    namespace = "com.allternit.feature.chat"
    compileSdk = 36

    defaultConfig {
        minSdk = 26
        // sherpa-onnx fills its config data classes over JNI by field name; keep them if the app ever minifies.
        consumerProguardFiles("consumer-rules.pro")
        buildConfigField("String", "LIGHT_STT", "\"$lightStt\"")
    }

    buildFeatures {
        compose = true
        // BuildConfig.LIGHT_STT, the catalog's `light` selection.
        buildConfig = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

dependencies {
    // Theme, FriendlyState, ThinkingOrb, Haptics and the Compose BOM.
    api(project(":core:design"))
    // The generated client (sessions, messages) and ApiCall for the hand-written routes.
    api(project(":core:api"))
    // POST /api/agent-chat frames (AgentChatStream, ChatStreamEvent).
    implementation(project(":core:stream"))
    // AllternitAuth.tokenProvider for the instance and upload calls.
    implementation(project(":core:auth"))
    // rememberLauncherForActivityResult (save a run_code file where the person picks).
    implementation(libs.activity.compose)
    // In-app Custom Tab for URL-mode MCP questions.
    implementation(libs.androidx.browser)
    // Wave H1: Cloud credits and the store sheet (Google Play Billing) for the credits and compute gates.
    implementation(project(":feature:billing"))
    // Delivery crew (S14): McpAppHost starts and stops the crew location service from the first-party delivery app's stop actions.
    implementation(project(":feature:delivery"))
    // Gap run GS-D: chat turns on the phone (ondevice/<id>#<quant> brains).
    implementation(project(":ondevice"))
    // Gap run GS-D: the own-key voice engine reads the Keystore-sealed voice keys (SealedSecret).
    implementation(project(":core:files"))
    // On-phone voice (iOS Core/Voice LocalVoiceEngine + VoicePackManager): sherpa-onnx runs Silero VAD, Moonshine and
    // Kokoro; Commons Compress unpacks the .tar.bz2 packs. The packs download at run time, never into the APK.
    implementation(sherpaOnnxAar)
    // TinyASR listening (voice/TinyAsr.kt). arm64-v8a and x86_64 only; other phones keep the recognizers above.
    // Left out when there is none: an unresolved module would stop Gradle before verifyTinyAsr can say what to run.
    if (tinyAsrAvailable) implementation(tinyAsrAar)
    implementation(libs.commons.compress)
    implementation(libs.kotlinx.serialization.json)
    testImplementation(libs.junit)
}

// The sherpa-onnx AAR comes from a GitHub release (settings.gradle.kts), not a signed Maven repository, so its bytes
// are checked against the sha256 GitHub lists for the v1.13.8 asset before anything compiles against it.
val sherpaOnnxSha256 = "633c24321e06b1fe79feafa03ea16cbc0f8a286641e2da3559bac91bdb13bd96"
val sherpaOnnxFiles: FileCollection = files(configurations.detachedConfiguration(dependencies.create(sherpaOnnxAar)))
val verifySherpaOnnx by tasks.registering {
    inputs.files(sherpaOnnxFiles)
    val expected = sherpaOnnxSha256
    val aar = sherpaOnnxFiles
    doLast {
        val file = aar.singleFile
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buf = ByteArray(1 shl 20)
            while (true) { val n = input.read(buf); if (n < 0) break; digest.update(buf, 0, n) }
        }
        val actual = digest.digest().joinToString("") { b -> "%02x".format(b) }
        check(actual == expected) { "sherpa-onnx AAR ${file.name}: sha256 $actual, expected $expected" }
    }
}

val tinyAsrFiles: FileCollection =
    if (tinyAsrAvailable) files(configurations.detachedConfiguration(dependencies.create(tinyAsrAar))) else files()
val verifyTinyAsr by tasks.registering {
    inputs.files(tinyAsrFiles)
    val pin = tinyAsrSha256
    val available = tinyAsrAvailable
    val aar = tinyAsrFiles
    val built = tinyAsrBuilt
    val command = "$platformRepo/scripts/build-tinyasr-artifacts.sh android"
    doLast {
        check(available) { "No sha256 is pinned for the TinyASR AAR, and $built does not exist. Build it, then run Gradle again:\n  $command" }
        // The build script writes <file>.sha256 last, so a half-written AAR does not pass.
        val sums = File("$built.sha256")
        val expected = pin.ifEmpty { if (sums.isFile) sums.readText().substringBefore(' ') else "" }
        check(Regex("[0-9a-f]{64}").matches(expected)) {
            if (pin.isEmpty()) "$sums is missing or damaged. Build the TinyASR AAR again:\n  $command"
            else "tinyAsrSha256 in feature/chat/build.gradle.kts is not a sha256."
        }
        val file = aar.singleFile
        val digest = MessageDigest.getInstance("SHA-256")
        file.inputStream().use { input ->
            val buf = ByteArray(1 shl 20)
            while (true) { val n = input.read(buf); if (n < 0) break; digest.update(buf, 0, n) }
        }
        val actual = digest.digest().joinToString("") { b -> "%02x".format(b) }
        check(actual == expected) { "TinyASR AAR $file: sha256 $actual, expected $expected" }
        logger.lifecycle("TinyASR AAR: ${if (pin.isEmpty()) "built from source" else "published file"}, $file, sha256 $actual")
    }
}
tasks.named("preBuild") { dependsOn(verifySherpaOnnx, verifyTinyAsr) }
