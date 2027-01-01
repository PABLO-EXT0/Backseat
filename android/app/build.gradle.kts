plugins { id("com.android.application") }

android {
    namespace = "space.vortexmc.backseat"
    compileSdk = 36
    defaultConfig {
        applicationId = "space.vortexmc.backseat"
        minSdk = 33
        targetSdk = 36
        // A release passes -PreleaseVersion=x.y.z; the code grows with it.
        val version = (project.findProperty("releaseVersion") as String?) ?: "0.1.10"
        val (major, minor, patch) = version.split('.').map(String::toInt)
        versionCode = major * 10_000 + minor * 100 + patch
        versionName = version
    }
    // The phone's side of the link is plain Kotlin, tested on a computer in android-link/.
    sourceSets { getByName("main") { kotlin.directories.add("../../android-link/src/main/kotlin") } }
    buildTypes {
        debug { applicationIdSuffix = ".debug" }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
    // The scanner asks for the camera through this and doesn't bring it along itself.
    implementation("androidx.core:core:1.17.0")
}
