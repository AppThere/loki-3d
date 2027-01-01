// The Loki 3D window on the desktop and Android, on the FFI crate (ffi/) through Loki Kit's engine binding (JNA),
// set up the way Loki Grid is.
plugins {
    alias(libs.plugins.kotlinMultiplatform)
    alias(libs.plugins.kotlinSerialization)
    alias(libs.plugins.composeMultiplatform)
    alias(libs.plugins.composeCompiler)
    alias(libs.plugins.androidApplication)
}

kotlin {
    // Declared before the targets and the javaMain edges below, as the kit does.
    applyDefaultHierarchyTemplate()
    jvm()
    androidTarget()
    sourceSets {
        // The desktop and Android share the JNA binding of the 3D view's functions (JnaViewFrames.kt).
        val javaMain by creating { dependsOn(commonMain.get()) }
        jvmMain { dependsOn(javaMain) }
        androidMain { dependsOn(javaMain) }
        commonMain.dependencies {
            implementation("com.appthere.loki:kit")
            implementation(compose.runtime)
            implementation(compose.foundation)
            implementation(compose.material3)
            implementation(compose.ui)
            implementation(libs.coroutines.core)
            implementation(libs.serialization.json)
            implementation(libs.lucide)
        }
        jvmMain {
            dependencies {
                implementation(compose.desktop.currentOs)
                implementation(libs.coroutines.swing)
                implementation(libs.jna)
            }
        }
        androidMain {
            dependencies {
                implementation(libs.androidx.activity.compose)
                implementation("${libs.jna.android.get()}@aar")
            }
        }
        jvmTest.dependencies {
            implementation(kotlin("test"))
        }
    }
}

compose.desktop {
    application {
        mainClass = "com.appthere.loki.l3d.MainKt"
        // The engine library built by scripts/build-desktop.sh (cargo build --release -p l3d-ffi).
        jvmArgs += "-Dloki.lib=${rootDir}/target/release"
    }
}

// Tests that drive the real engine load target/release/libl3d_ffi, so it is rebuilt first, as Loki Text does.
// Cargo does nothing when it is up to date.
val buildEngine by tasks.registering(Exec::class) {
    workingDir = rootDir
    commandLine("cargo", "build", "--release", "-p", "l3d-ffi")
}
tasks.withType<Test>().configureEach {
    dependsOn(buildEngine)
    systemProperty("loki.lib", "${rootDir}/target/release")
}

android {
    namespace = "com.appthere.loki.l3d"
    compileSdk = 35
    defaultConfig {
        applicationId = "com.appthere.loki.l3d"
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }
    // libl3d_ffi.so per ABI, built by scripts/build-android.sh into src/androidMain/jniLibs.
    sourceSets["main"].jniLibs.srcDir("src/androidMain/jniLibs")

    buildTypes {
        release {
            // Signed with the debug key ONLY so a release build installs on one's own devices; real
            // distribution needs its own key. R8 stays off until JNA's reflection has keep rules.
            isMinifyEnabled = false
            signingConfig = signingConfigs.getByName("debug")
        }
    }
}
