import java.io.File

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.compose.compiler)
}

// The Android version mirrors `core/Cargo.toml`'s `[workspace.package] version` unless explicitly
// overridden with FOLDCLIP_VERSION. versionCode encodes SemVer as MAJOR*1_000_000 + MINOR*1_000 +
// PATCH so every core release maps monotonically and deterministically to an Android version code.
val repoRoot = rootProject.layout.projectDirectory.asFile.resolve("../..").canonicalFile
val coreCargoToml = rootProject.layout.projectDirectory.file("../../core/Cargo.toml")
val coreVersionProvider = providers.fileContents(coreCargoToml).asText.map { text ->
    Regex("""(?m)^\s*version\s*=\s*"([^"]+)"\s*$""").find(text)?.groupValues?.get(1)
        ?: error("Could not read [workspace.package] version from core/Cargo.toml")
}
val appVersionName = providers.environmentVariable("FOLDCLIP_VERSION")
    .orElse(coreVersionProvider)
    .get()
    .trim()
    .removePrefix("v")

fun versionCodeFromSemver(version: String): Int {
    val match = Regex("""^(\d+)\.(\d+)\.(\d+)(?:[-+].*)?$""").matchEntire(version)
        ?: throw GradleException("Core version '$version' must follow MAJOR.MINOR.PATCH")
    val major = match.groupValues[1].toInt()
    val minor = match.groupValues[2].toInt()
    val patch = match.groupValues[3].toInt()
    if (major !in 0..2000 || minor !in 0..999 || patch !in 0..999) {
        throw GradleException("Core version '$version' is outside the supported versionCode range")
    }
    return major * 1_000_000 + minor * 1_000 + patch
}

val androidVersionCode = versionCodeFromSemver(appVersionName)

data class AndroidSigningData(
    val storeFile: File,
    val storePassword: String,
    val keyAlias: String,
    val keyPassword: String,
)

// Signing comes only from CI-injected environment variables pointing at the keystore decoded to
// $RUNNER_TEMP; nothing is read from or written to the repository. A fork PR has no secrets and
// falls back to the default debug keystore.
val signingData: AndroidSigningData? = run {
    val keystorePath = System.getenv("ANDROID_KEYSTORE_PATH")?.takeIf { it.isNotBlank() }
    val storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")?.takeIf { it.isNotBlank() }
    val keyAlias = System.getenv("ANDROID_KEY_ALIAS")?.takeIf { it.isNotBlank() }
    val keyPassword = System.getenv("ANDROID_KEY_PASSWORD")?.takeIf { it.isNotBlank() }
    if (keystorePath == null || storePassword == null || keyAlias == null || keyPassword == null) {
        null
    } else {
        val storeFile = File(keystorePath)
        if (!storeFile.isFile) {
            throw GradleException("ANDROID_KEYSTORE_PATH points to a missing keystore file")
        }
        AndroidSigningData(storeFile, storePassword, keyAlias, keyPassword)
    }
}

android {
    namespace = "com.foldclip.app"
    compileSdk = 36
    buildToolsVersion = "36.0.0"

    defaultConfig {
        applicationId = "com.foldclip.app"
        minSdk = 30
        targetSdk = 36
        versionCode = androidVersionCode
        versionName = appVersionName

        ndk {
            // Foldclip Android ships arm64-v8a only; JNA's other ABI payloads are filtered out too.
            abiFilters += "arm64-v8a"
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    signingConfigs {
        if (signingData != null) {
            create("foldclip") {
                storeFile = signingData.storeFile
                storePassword = signingData.storePassword
                keyAlias = signingData.keyAlias
                keyPassword = signingData.keyPassword
            }
        }
    }

    buildTypes {
        debug {
            if (signingData != null) {
                // CI builds a debug APK, signed with the fixed Android keystore when secrets exist.
                signingConfig = signingConfigs.getByName("foldclip")
            }
        }
        release {
            isMinifyEnabled = false
            if (signingData != null) {
                signingConfig = signingConfigs.getByName("foldclip")
            }
        }
    }

    buildFeatures {
        aidl = true
        compose = true
    }

    sourceSets {
        getByName("main") {
            // CI generates these via scripts/gen-bindings.sh and cargo-ndk; both live under the
            // repository build/ directory so generated artifacts are never committed.
            // AGP 9's built-in Kotlin compiles only the `kotlin` source set, so the generated
            // UniFFI bindings must be registered here (a `java.srcDir` is not on its source path).
            kotlin.srcDir(repoRoot.resolve("build/android-bindings/kotlin"))
            jniLibs.srcDir(repoRoot.resolve("build/android-ffi"))
        }
    }

    packaging {
        resources {
            excludes += "/META-INF/{AL2.0,LGPL2.1}"
        }
    }
}

// Expose the resolved Android version so the release workflow can verify that the tag, Cargo.toml
// and Gradle versionName/versionCode all agree before anything is published.
tasks.register("printVersionInfo") {
    doLast {
        println("versionName=$appVersionName")
        println("versionCode=$androidVersionCode")
    }
}

// A release APK must never be unsigned. The workflow injects the fixed keystore; local release
// tasks without those environment variables fail explicitly instead of producing an unsigned APK.
gradle.taskGraph.whenReady {
    if (signingData == null && allTasks.any { it.name.contains("Release") }) {
        throw GradleException(
            "Release builds require fixed Android signing: set ANDROID_KEYSTORE_PATH, " +
                "ANDROID_KEYSTORE_PASSWORD, ANDROID_KEY_ALIAS and ANDROID_KEY_PASSWORD",
        )
    }
}

dependencies {
    implementation(libs.androidx.activity.compose)
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons.core)
    debugImplementation(libs.androidx.compose.ui.tooling)
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.lifecycle.viewmodel.ktx)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.datastore.preferences)
    // Optional Shizuku listener; absent Shizuku silently falls back to channels 1–3.
    implementation(libs.shizuku.api)
    implementation(libs.shizuku.provider)
    // UniFFI 0.33's Kotlin/JNA bindings need the JNA Android AAR with libjnidispatch.so.
    implementation("net.java.dev.jna:jna:${libs.versions.jna.get()}@aar")

    testImplementation(libs.junit)
    testImplementation(libs.kotlinx.coroutines.test)
}
