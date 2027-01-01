import org.gradle.api.file.RegularFileProperty
import org.gradle.api.provider.ValueSource
import org.gradle.api.provider.ValueSourceParameters

plugins {
    id("com.android.application") version "8.11.0"
    id("org.jetbrains.kotlin.android") version "2.1.20"
    id("org.jetbrains.kotlin.plugin.compose") version "2.1.20"
    id("org.jetbrains.kotlin.plugin.serialization") version "2.1.20"
}

val repo = rootDir.parentFile
fun fromVersionScript(about: String) = providers.exec {
    commandLine(repo.resolve("scripts/version.sh"), about)
}.standardOutput.asText.get().trim()

val drawings = repo.resolve("ios/Meh/Assets.xcassets/Icons")
val lucide by tasks.registering(Exec::class) {
    val icons = layout.buildDirectory.dir("generated/lucide")
    val script = repo.resolve("scripts/phone-icons.mjs")
    inputs.files(script, repo.resolve("Cargo.lock"))
    inputs.dir(drawings)
    inputs.dir(repo.resolve("brand/icons/engraved"))
    outputs.dir(icons)
    commandLine("node", script, "android", icons.get().asFile.parentFile)
}

val mobileFiles = layout.buildDirectory.dir("generated/mobile")
val phoneResources by tasks.registering(Sync::class) {
    into(mobileFiles)
    from(repo.resolve("crates/meh-app/fonts")) {
        include("*.ttf")
        rename { it.lowercase().replace('-', '_') }
        into("res/font")
    }
    from(listOf(drawings, lucide)) {
        include("**/*.svg")
        eachFile { path = "assets/icons/$name" }
        includeEmptyDirs = false
    }
    from(repo.resolve("brand/greetings")) {
        include("*.png")
        exclude("*-writing.png")
        into("assets/greetings")
    }
    from(repo.resolve("brand/android/foreground.png")) {
        into("res/drawable-nodpi")
    }
    from(repo.resolve("brand/android")) {
        include("monochrome.svg", "notification.svg")
        into("res/drawable")
        rename { it.replace(".svg", ".xml") }
        filter { svg: String ->
            val size = svg.substringAfter("viewBox=\"0 0 ").substringBefore(" ")
            val path = svg.substringAfter(" d=\"").substringBefore('"')
            """<vector xmlns:android="http://schemas.android.com/apk/res/android"
                android:width="${size}dp" android:height="${size}dp"
                android:viewportWidth="$size" android:viewportHeight="$size">
                <path android:fillColor="#ffffff" android:fillType="evenOdd" android:pathData="$path"/>
            </vector>"""
        }
    }
}

val conversation by tasks.registering(Exec::class) {
    val page = layout.buildDirectory.dir("generated/page")
    inputs.files(fileTree(repo.resolve("web/conversation/src")))
    inputs.files("build.gradle.kts", repo.resolve("scripts/pages.sh"), repo.resolve("web/conversation/build.mjs"),
        repo.resolve("web/conversation/package-lock.json"))
    outputs.dir(page)
    commandLine(repo.resolve("scripts/pages.sh"), page.get().asFile)
}

val pageAssets = layout.buildDirectory.dir("generated/page-assets")
val conversationAssets by tasks.registering(Sync::class) {
    from(conversation) {
        include("conversation.html", "frame.html")
    }
    into(pageAssets)
}

android {
    namespace = "tools.meh.phone"
    compileSdk = 36
    buildToolsVersion = "36.1.0"
    ndkVersion = "29.0.14206865"
    defaultConfig {
        applicationId = "tools.meh.phone"
        minSdk = 28
        targetSdk = 36
        versionCode = fromVersionScript("--build").toInt()
        versionName = fromVersionScript("--name")
        manifestPlaceholders["name"] = "meh"
        ndk { abiFilters += providers.gradleProperty("abi").getOrElse("x86_64") }
    }
    buildTypes {
        debug {
            applicationIdSuffix = ".dev"
            manifestPlaceholders["name"] = "meh dev"
        }
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    externalNativeBuild {
        cmake {
            path = file("src/main/cpp/CMakeLists.txt")
            version = "3.31.6"
        }
    }
    sourceSets["main"].apply {
        res.srcDir(mobileFiles.map { it.dir("res") })
        assets.srcDirs(mobileFiles.map { it.dir("assets") }, pageAssets)
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin { compilerOptions { jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17 } }

abstract class RustlsPlatformVerifierVersion : ValueSource<String, RustlsPlatformVerifierVersion.Params> {
    interface Params : ValueSourceParameters {
        val lockFile: RegularFileProperty
    }

    override fun obtain(): String {
        val lines = parameters.lockFile.get().asFile.readLines()
        val index = lines.indexOfFirst { it.trim() == """name = "rustls-platform-verifier-android"""" }
        val version = if (index < 0) null else lines.drop(index + 1)
            .firstOrNull { it.trimStart().startsWith("version = ") }
            ?.substringAfter('"', "")
            ?.substringBefore('"', "")
            ?.takeIf { it.isNotEmpty() }
        return version ?: error("rustls-platform-verifier-android not found in Cargo.lock")
    }
}

val rustlsPlatformVerifierVersion = providers.of(RustlsPlatformVerifierVersion::class.java) {
    parameters.lockFile.set(repo.resolve("Cargo.lock"))
}

configurations.configureEach {
    resolutionStrategy.eachDependency {
        if (requested.group == "org.rustls" && requested.name == "rustls-platform-verifier") {
            useVersion(rustlsPlatformVerifierVersion.get())
            because("must match rustls-platform-verifier-android in Cargo.lock")
        }
    }
}

configurations.matching { it.name in listOf("debugRuntimeClasspath", "releaseRuntimeClasspath") }.configureEach {
    resolutionStrategy.activateDependencyLocking()
}

tasks.named("preBuild") { dependsOn(phoneResources, conversationAssets) }

dependencies {
    implementation(platform("androidx.compose:compose-bom:2025.08.01"))
    implementation("androidx.compose.foundation:foundation")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.activity:activity-compose:1.10.1")
    implementation("androidx.webkit:webkit:1.14.0")
    implementation("androidx.work:work-runtime:2.10.2")
    implementation("com.caverock:androidsvg-aar:1.4")
    implementation("androidx.fragment:fragment-ktx:1.8.8")
    implementation("androidx.biometric:biometric:1.1.0")
    implementation("androidx.camera:camera-camera2:1.4.2")
    implementation("androidx.camera:camera-lifecycle:1.4.2")
    implementation("androidx.camera:camera-view:1.4.2")
    implementation("com.google.zxing:core:3.5.3")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.8.1")
    implementation("org.rustls:rustls-platform-verifier")
    testImplementation("junit:junit:4.13.2")
}
