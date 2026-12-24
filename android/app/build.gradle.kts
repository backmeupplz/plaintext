import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

// The release's version, committed by the version bump, so a build from a tag (F-Droid's) gets the same one.
val version = Properties().apply { rootProject.file("version.properties").inputStream().use { load(it) } }

// The release key lives outside git ("Plaintext: Android release keystore" in Plaintext's AI agents vault): android/keystore.properties
// and the .jks it names. Without it, release builds come out unsigned (CI).
val keys = Properties().apply { rootProject.file("keystore.properties").takeIf { it.exists() }?.inputStream()?.use { load(it) } }

android {
    namespace = "com.borodutch.plaintext"
    compileSdk { version = release(37) { minorApiLevel = 2 } } // Compose 1.13 asks for 37.1 or later
    ndkVersion = "28.2.13676358" // build.sh's, so the libraries Gradle strips again come out the same everywhere
    defaultConfig {
        applicationId = "com.borodutch.plaintext"
        minSdk = 29
        targetSdk = 36
        // Minutes since the epoch, so every build installs over the last one without a bump. Release builds pass the
        // release's (android/version.properties) as ORG_GRADLE_PROJECT_versionCode, and CI pins it, or each new minute
        // would rebuild everything from the manifest on.
        versionCode = providers.gradleProperty("versionCode").map { it.toInt() }.getOrElse((System.currentTimeMillis() / 60_000).toInt())
        versionName = providers.gradleProperty("versionName").getOrElse(version.getProperty("versionName"))
        // The ABIs build.sh compiles Rust for; dependencies' other ABIs would install on phones the app can't run on.
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }
    signingConfigs {
        if (keys.isNotEmpty()) create("release") {
            storeFile = rootProject.file(keys.getProperty("storeFile"))
            storePassword = keys.getProperty("storePassword")
            keyAlias = keys.getProperty("keyAlias")
            keyPassword = keys.getProperty("keyPassword")
        }
    }
    // play: Google Play's build, with its billing, rating dialog and Credential Exchange import (which runs in Play services).
    // foss: everywhere else (F-Droid, the release's APK), without Google's libraries; pays through Stripe.
    flavorDimensions += "store"
    productFlavors {
        create("play") { dimension = "store"; buildConfigField("boolean", "PLAY", "true") }
        create("foss") { dimension = "store"; buildConfigField("boolean", "PLAY", "false") }
    }
    buildFeatures { compose = true; buildConfig = true }
    // The languages in res/values-*/ (tools/i18n.py), for the system's per-app language setting (Android 13+).
    androidResources { generateLocaleConfig = true }
    // Reproducible: F-Droid rebuilds the release's APK from its tag and must get the same bytes, so nothing about
    // the build machine or checkout goes in.
    dependenciesInfo { includeInApk = false }
    // build.sh puts the Rust libraries and their Kotlin bindings here.
    sourceSets["main"].kotlin.srcDir("build/generated/uniffi")
    sourceSets["main"].jniLibs.srcDir("build/generated/jniLibs")
    sourceSets["main"].assets.srcDir("build/generated/assets") // BRANDS.md, the built-in logos' licenses
    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.findByName("release")
            vcsInfo { include = false }
        }
        debug { applicationIdSuffix = ".debug" }
    }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended") // R8 strips the unused ones
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.biometric:biometric:1.4.0")
    implementation("androidx.autofill:autofill:1.3.0") // inline suggestions: logins in the keyboard's bar (Android 11+)
    implementation("androidx.credentials:credentials:1.6.0") // passkeys: the Credential Manager provider (Android 14+)
    // Credential Exchange import: the system's "move from another app" sheet, which runs in Play Services.
    implementation("androidx.credentials.providerevents:providerevents:1.0.0-beta01")
    "playImplementation"("androidx.credentials.providerevents:providerevents-play-services:1.0.0-beta01")
    implementation("androidx.fragment:fragment:1.9.2") // biometric pulls an old one that breaks activity results
    implementation("androidx.camera:camera-camera2:1.7.0")
    implementation("androidx.camera:camera-lifecycle:1.7.0")
    implementation("androidx.camera:camera-view:1.7.0")
    // Google Play's billing, used only when Google Play installed the app (src/play/…/Play.kt).
    "playImplementation"("com.android.billingclient:billing:9.2.1")
    "playImplementation"("com.google.android.play:review:2.0.2") // Google Play's rating dialog
    implementation("com.google.zxing:core:3.5.4") // QR codes: draw and decode, no Play Services
    // Security keys over NFC and USB (CTAP), for adding one to sign in with; no Play Services, so GrapheneOS too.
    implementation("com.yubico.yubikit:android:3.4.0")
    implementation("com.yubico.yubikit:fido:3.4.0")
    implementation("net.java.dev.jna:jna:5.19.1@aar") // what UniFFI's Kotlin bindings call Rust through
    testImplementation("junit:junit:4.13.2")
}
