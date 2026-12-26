// The phone's side of the link, as plain Kotlin, so it is tested on a computer.
// The Android app includes these sources.
plugins {
    kotlin("jvm") version "2.2.21"
}

dependencies {
    // Android has org.json built in.
    compileOnly("org.json:json:20250517")
    testImplementation("org.json:json:20250517")
    testImplementation(kotlin("test"))
}

tasks.test {
    useJUnitPlatform()
    // The end-to-end test runs when these point at a running laptop side.
    environment("PHONE_REMOTE_LINK", System.getenv("PHONE_REMOTE_LINK") ?: "")
    testLogging { events("passed", "skipped", "failed"); showStandardStreams = true; exceptionFormat = org.gradle.api.tasks.testing.logging.TestExceptionFormat.FULL }
    outputs.upToDateWhen { false }
}
