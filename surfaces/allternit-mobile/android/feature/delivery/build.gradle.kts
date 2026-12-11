// :feature:delivery (Delivery crew program, step S14; contract docs/contracts/CONTRACT-delivery-2026-12-11.md).
// The crew's location while a stop is en_route (foreground service, POST /api/v2/delivery/pings), the share target
// "Add delivery order" (photo -> POST /photos -> POST /intake -> the draft), and the 30 s foreground outbox poll hook
// (the executor that sends approved texts is S15's). Android has no FCM here: the poll replaces push (contract section 19).
// Declared in this module's own manifest; only the nativeapp flavor of :app (through :feature:chat) reaches it.
plugins {
    alias(libs.plugins.android.library)
    alias(libs.plugins.kotlin.android)
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "com.allternit.feature.delivery"
    compileSdk = 36

    defaultConfig {
        minSdk = 26
    }

    buildFeatures {
        compose = true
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
    // ApiClients, ApiConfig, ApiCall, ApiResult.
    implementation(project(":core:api"))
    // AllternitAuth: the token and the signed-in state (the service stops at sign-out).
    implementation(project(":core:auth"))
    // AllternitTheme (white + neutral fill) and the compose libraries.
    api(project(":core:design"))
    implementation(libs.activity.compose)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.kotlinx.coroutines.android)
    testImplementation(libs.junit)
    testImplementation("org.json:json:20240303") // same JVM JSON edge used by :app tests
}
