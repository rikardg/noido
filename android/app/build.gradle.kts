import org.gradle.process.ExecOperations

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.compose)
}

val repo: File = rootDir.parentFile
val rustTarget: File =
    providers.environmentVariable("CARGO_TARGET_DIR").map(::File).getOrElse(repo.resolve("target"))

/** The Rust library for the desktop, which the unit tests load. */
val rustForTests = tasks.register<Exec>("rustForTests") {
    workingDir = repo
    commandLine("cargo", "build", "--locked", "-p", "noido-android", "--features", "stories")
}

/** The Rust library for the app. Cargo knows what has changed. */
abstract class RustForAndroid @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:Internal
    abstract val repo: DirectoryProperty

    @get:Input
    abstract val minSdk: Property<Int>

    @get:OutputDirectory
    abstract val into: DirectoryProperty

    init {
        outputs.upToDateWhen { false }
    }

    @TaskAction
    fun build() {
        exec.exec {
            workingDir(repo)
            commandLine(
                "cargo", "ndk", "-t", "arm64-v8a", "-P", minSdk.get(), "-o", into.get().asFile,
                "build", "--release", "--locked", "-p", "noido-android",
            )
        }
    }
}

val rustForAndroid = tasks.register<RustForAndroid>("rustForAndroid") {
    repo = rootDir.parentFile
    minSdk = 28
}

android {
    namespace = "io.github.rikardg.noido"
    compileSdk { version = release(37) { minorApiLevel = 1 } }

    defaultConfig {
        applicationId = "io.github.rikardg.noido"
        minSdk = 28
        targetSdk = 37
        versionCode = 1
        versionName = "0.1.0"
        ndk { abiFilters += "arm64-v8a" }
    }
    buildFeatures { compose = true }
    testOptions.unitTests {
        isIncludeAndroidResources = true
        all {
            it.dependsOn(rustForTests)
            // Robolectric has several class loaders in a process, and only
            // one of them can load the Rust library.
            it.forkEvery = 1
            it.maxParallelForks = 3
            // As inputs too, so that the tests run again after a change there.
            it.inputs.file(rustTarget.resolve("debug/" + System.mapLibraryName("noido_android")))
            it.inputs.dir(repo.resolve("fixtures"))
            it.inputs.dir(repo.resolve("stories"))
            it.systemProperty("noido.fixtures", repo.resolve("fixtures").path)
            it.systemProperty("noido.stories", repo.resolve("stories").path)
            it.systemProperty("java.library.path", rustTarget.resolve("debug").path)
        }
    }
}

androidComponents {
    onVariants { variant ->
        variant.sources.jniLibs?.addGeneratedSourceDirectory(rustForAndroid, RustForAndroid::into)
    }
}

dependencies {
    implementation(platform(libs.compose.bom))
    implementation(libs.compose.material3)
    implementation(libs.activity.compose)
    implementation(libs.lifecycle.viewmodel.compose)
    debugImplementation(libs.compose.ui.test.manifest)
    testImplementation(platform(libs.compose.bom))
    testImplementation(libs.compose.ui.test)
    testImplementation(libs.junit)
    testImplementation(libs.robolectric)
}
