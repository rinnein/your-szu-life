buildscript {
    repositories {
        google()
        mavenCentral()
    }
    dependencies {
        classpath("com.android.tools.build:gradle:8.11.0")
        classpath("org.jetbrains.kotlin:kotlin-gradle-plugin:2.2.21")
    }
}

allprojects {
    repositories {
        google()
        mavenCentral()
    }
    // Runtime JDK and output bytecode are independent. Avoid Java 8's retired
    // compiler target while keeping Java and Kotlin aligned in app and plugins.
    pluginManager.withPlugin("com.android.library") {
        extensions.configure<com.android.build.api.variant.LibraryAndroidComponentsExtension> {
            finalizeDsl { library ->
                library.compileOptions.sourceCompatibility = JavaVersion.VERSION_17
                library.compileOptions.targetCompatibility = JavaVersion.VERSION_17
            }
        }
    }
    tasks.withType<org.jetbrains.kotlin.gradle.tasks.KotlinCompile>().configureEach {
        compilerOptions.jvmTarget.set(org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17)
    }
}

tasks.register("clean").configure {
    delete("build")
}


// Tauri's AppPlugin can take over back handling when its WebView has history.
// Keep app-owned Activities on the state-aware application handler instead,
// and route Tauri's fallback through AndroidX's dispatcher API.
project(":tauri-android") {
    val upstream = layout.projectDirectory.file("src/main/java/app/tauri/AppPlugin.kt")
    val generated = layout.buildDirectory.dir("generated/szu-back-navigation")
    val patchAppBack = tasks.register("prepareSzuAppBackNavigation") {
        inputs.file(upstream)
        outputs.dir(generated)
        doLast {
            val source = upstream.asFile.readText().replace("\r\n", "\n")
            val hash = java.security.MessageDigest.getInstance("SHA-256")
                .digest(source.toByteArray()).joinToString("") { "%02x".format(it) }
            check(hash == "38087483770c76263ddea51a609fad1138670f1ae100bf1ff1d705821bc13ae7") {
                "Tauri AppPlugin changed: review the predictive-back compatibility patch before building."
            }
            val patched = source
                .replace(
                    "callback.isEnabled = hasListener(BACK_BUTTON_EVENT) || webView?.canGoBack() == true",
                    "callback.isEnabled = activity !is AppBackNavigationOwner &&\n" +
                        "        (hasListener(BACK_BUTTON_EVENT) || webView?.canGoBack() == true)",
                )
                .replace(
                    "this@AppPlugin.activity.onBackPressed()",
                    "(this@AppPlugin.activity as AppCompatActivity).onBackPressedDispatcher.onBackPressed()",
                ) + "\n/** Activity supplies its own state-aware back navigation. */\ninterface AppBackNavigationOwner\n"
            val output = generated.get().file("app/tauri/SzuAppPlugin.kt").asFile
            output.parentFile.mkdirs()
            output.writeText(patched)
        }
    }
    pluginManager.withPlugin("org.jetbrains.kotlin.android") {
        extensions.configure<org.jetbrains.kotlin.gradle.dsl.KotlinAndroidProjectExtension> {
            sourceSets.getByName("main").kotlin {
                srcDir(generated)
            }
        }
        tasks.withType<org.jetbrains.kotlin.gradle.tasks.KotlinCompile>().configureEach {
            exclude { it.file == upstream.asFile }
            dependsOn(patchAppBack)
        }
    }
}
