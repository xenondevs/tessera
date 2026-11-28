rootProject.name = "tessera"

pluginManagement {
    repositories {
        exclusiveContent {
            forRepository {
                maven("https://maven.fabricmc.net/") { name = "fabric" }
            }
            filter {
                includeGroupAndSubgroups("net.fabricmc")
                includeGroup("fabric-loom")
            }
        }
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositories {
        mavenCentral()
    }
    versionCatalogs {
        create("libs")
    }
}

if (!providers.gradleProperty("publishOnly").isPresent) {
    include("capture:tessera-capture-common")
    include("capture:tessera-capture-fabric")
    include("capture:tessera-capture-neoforge")
}

include("tessera-native")
project(":tessera-native").projectDir = file("native")
