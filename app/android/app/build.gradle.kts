import java.util.Properties

plugins {
    id("com.android.application")
    // The Flutter Gradle Plugin must be applied after the Android and Kotlin Gradle plugins.
    id("dev.flutter.flutter-gradle-plugin")
}

val keys = Properties()
val keyFile = rootProject.file(System.getenv("WD_KEY_PROPERTIES") ?: "key.properties")
if (keyFile.exists()) keyFile.inputStream().use { keys.load(it) }

android {
    namespace = "world.desktop"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion
    System.getenv("ANDROID_NDK_HOME")?.let { home ->
        ndkPath = home
        ndkVersion = file("$home/source.properties").readLines()
            .first { it.startsWith("Pkg.Revision") }.substringAfter("=").trim()
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        applicationId = "world.desktop"
        // You can update the following values to match your application needs.
        // For more information, see: https://flutter.dev/to/review-gradle-config.
        minSdk = 30
        targetSdk = flutter.targetSdkVersion
        // Uses the version code from pubspec.yaml. When using split APKs, 1000 * ABI_VERSION
        // is added automatically by Flutter. (https://developer.android.com/studio/build/configure-apk-splits#configure-APK-versions)
        // You can force using the value of versionCode by specifying the `-P force-version-code-ignoring-abi=true`
        // flag during build.
        versionCode = flutter.versionCode
        versionName = flutter.versionName
    }

    signingConfigs {
        if (keyFile.exists()) create("upload") {
            storeFile = rootProject.file(keys.getProperty("storeFile"))
            storePassword = keys.getProperty("storePassword")
            keyAlias = keys.getProperty("keyAlias")
            keyPassword = keys.getProperty("keyPassword")
        }
    }
    buildTypes {
        release {
            signingConfig = signingConfigs.findByName("upload")
            isMinifyEnabled = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
}

val nativeBuild = tasks.register<Exec>("buildWdFfi") {
    val home = System.getenv("ANDROID_NDK_HOME")
        ?: androidComponents.sdkComponents.sdkDirectory.get().asFile.resolve("ndk/${android.ndkVersion}").absolutePath
    val profile = if (gradle.startParameter.taskNames.any { it.contains("debug", ignoreCase = true) }) "debug" else "release"
    commandLine(System.getenv("PYTHON") ?: "python", rootProject.file("build_rust.py"), home, profile)
}
tasks.named("preBuild") { dependsOn(nativeBuild) }
tasks.matching { it.name == "preReleaseBuild" }.configureEach {
    doFirst { check(keyFile.isFile) { "Configure android/key.properties before signing" } }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

flutter {
    source = "../.."
}
