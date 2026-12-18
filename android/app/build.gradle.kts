import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("org.jetbrains.kotlin.plugin.compose")
}

// Release signing comes from environment variables (GitHub Actions secrets).
// Without them, the APK is signed with the debug key (fine for testing; updates
// then need an uninstall first, because each machine's debug key differs).
val keystore: String? = System.getenv("FEMO_KEYSTORE")

// One version for every app: read from the workspace Cargo.toml.
// versionCode = major*10000 + minor*100 + patch (0.3.0 -> 300).
val femoVersion: String = Regex("""(?m)^version\s*=\s*"([0-9.]+)"""")
    .find(rootProject.file("../Cargo.toml").readText())!!.groupValues[1]
val femoVersionCode: Int = femoVersion.split('.').map { it.toInt() }.let { (a, b, c) -> a * 10000 + b * 100 + c }

android {
    namespace = "io.github.jaeq0527.femo"
    compileSdk = 36

    defaultConfig {
        applicationId = "io.github.jaeq0527.femo"
        minSdk = 26
        targetSdk = 36
        versionCode = femoVersionCode
        versionName = femoVersion
        // ARM only: every Android handheld uses ARM. (x86_64 was only for emulators.)
        ndk { abiFilters += listOf("arm64-v8a", "armeabi-v7a") }
    }

    signingConfigs {
        if (keystore != null) {
            create("release") {
                storeFile = file(keystore)
                storePassword = System.getenv("FEMO_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("FEMO_KEY_ALIAS")
                keyPassword = System.getenv("FEMO_KEY_PASSWORD")
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures { compose = true }
}

kotlin {
    compilerOptions { jvmTarget.set(JvmTarget.JVM_17) }
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2025.09.00"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.11.0")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.9.4")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.10.2")
    // UniFFI's generated Kotlin calls the Rust library through JNA.
    implementation("net.java.dev.jna:jna:5.17.0@aar")
}
