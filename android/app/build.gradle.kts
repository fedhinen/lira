import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

val repo: File = rootDir.parentFile
val rustLibs: File = layout.buildDirectory.dir("rust/jniLibs").get().asFile
val rustKotlin: File = layout.buildDirectory.dir("rust/kotlin").get().asFile
// La misma versión que el escritorio.
val liraVersion = Regex("(?m)^version = \"(.+)\"").find(repo.resolve("Cargo.toml").readText())!!.groupValues[1]

// Clave de release, fuera del repositorio. Sin ella el APK de release sale sin firmar.
val releaseKey = File(System.getProperty("user.home"), ".android-keys/lira.properties").takeIf { it.exists() }
    ?.let { f -> Properties().apply { f.inputStream().use(::load) } }

android {
    namespace = "dev.lira.app"
    compileSdk { version = release(37) { minorApiLevel = 2 } }
    ndkVersion = "28.2.13676358"
    defaultConfig {
        applicationId = "dev.lira.app"
        minSdk = 29
        targetSdk = 36
        versionName = liraVersion
        versionCode = liraVersion.split(".").fold(0) { n, p -> n * 100 + p.toInt() }
        ndk { abiFilters += "arm64-v8a" }
    }
    if (releaseKey != null) {
        val release = signingConfigs.create("release") {
            storeFile = File(releaseKey.getProperty("storeFile"))
            storePassword = releaseKey.getProperty("storePassword")
            keyAlias = releaseKey.getProperty("keyAlias")
            keyPassword = releaseKey.getProperty("keyPassword")
        }
        buildTypes.getByName("release") { signingConfig = release }
    }
    buildFeatures { compose = true }
    sourceSets.getByName("main") {
        jniLibs.directories.add(rustLibs.path)
        kotlin.directories.add(rustKotlin.path)
    }
}

// Siempre en release: sin optimizar, TinyASR no llega a tiempo real. Cargo ya sabe si hay cambios.
val cargoBuild = tasks.register<Exec>("cargoBuild") {
    workingDir = repo
    environment("ANDROID_NDK_HOME", androidComponents.sdkComponents.ndkDirectory.get().asFile.path)
    commandLine(
        "cargo", "ndk", "-t", "arm64-v8a", "-P", "29", "-o", rustLibs.path,
        "build", "--release", "-p", "lira-mobile",
    )
}
val uniffiKotlin = tasks.register<Exec>("uniffiKotlin") {
    dependsOn(cargoBuild)
    workingDir = repo
    commandLine(
        "cargo", "run", "--quiet", "-p", "lira-mobile", "--features", "bindgen", "--bin", "uniffi-bindgen", "--",
        "generate", "target/aarch64-linux-android/release/liblira_mobile.so",
        "--language", "kotlin", "--no-format", "--out-dir", rustKotlin.path,
    )
}
tasks.named("preBuild") { dependsOn(uniffiKotlin) }

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
}
