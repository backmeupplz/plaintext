import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

// The release key lives outside git (Vaultwarden "Plaintext: Android release keystore"): android/keystore.properties
// and the .jks it names. Without it, release builds come out unsigned (CI).
val keys = Properties().apply { rootProject.file("keystore.properties").takeIf { it.exists() }?.inputStream()?.use { load(it) } }

android {
    namespace = "com.borodutch.plaintext"
    compileSdk = 37
    defaultConfig {
        applicationId = "com.borodutch.plaintext"
        minSdk = 29
        targetSdk = 36
        // Minutes since the epoch, so every build installs over the last one without a bump. CI pins it
        // (ORG_GRADLE_PROJECT_versionCode), or each new minute would rebuild everything from the manifest on.
        versionCode = providers.gradleProperty("versionCode").map { it.toInt() }.getOrElse((System.currentTimeMillis() / 60_000).toInt())
        versionName = providers.gradleProperty("versionName").getOrElse("0.1.0")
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
    buildFeatures { compose = true; buildConfig = true }
    dependenciesInfo { includeInApk = false }
    // build.sh puts the Rust libraries and their Kotlin bindings here.
    sourceSets["main"].kotlin.srcDir("build/generated/uniffi")
    sourceSets["main"].jniLibs.srcDir("build/generated/jniLibs")
    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            signingConfig = signingConfigs.findByName("release")
        }
        debug { applicationIdSuffix = ".debug" }
    }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.09.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended") // R8 strips the unused ones
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.biometric:biometric:1.1.0")
    implementation("androidx.credentials:credentials:1.6.0") // passkeys: the Credential Manager provider (Android 14+)
    // Credential Exchange import: the system's "move from another app" sheet, which runs in Play Services.
    implementation("androidx.credentials.providerevents:providerevents:1.0.0-beta01")
    implementation("androidx.credentials.providerevents:providerevents-play-services:1.0.0-beta01")
    implementation("androidx.fragment:fragment:1.8.9") // biometric pulls an old one that breaks activity results
    implementation("androidx.camera:camera-camera2:1.5.1")
    implementation("androidx.camera:camera-lifecycle:1.5.1")
    implementation("androidx.camera:camera-view:1.5.1")
    // Google Play's billing, used only when Google Play installed the app (Play.kt).
    implementation("com.android.billingclient:billing:9.1.0")
    implementation("com.google.zxing:core:3.5.4") // QR codes: draw and decode, no Play Services
    // Security keys over NFC and USB (CTAP), for adding one to sign in with; no Play Services, so GrapheneOS too.
    implementation("com.yubico.yubikit:android:3.3.0")
    implementation("com.yubico.yubikit:fido:3.3.0")
    implementation("net.java.dev.jna:jna:5.18.1@aar") // what UniFFI's Kotlin bindings call Rust through
    testImplementation("junit:junit:4.13.2")
}
