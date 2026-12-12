# Bumps the version in gradle.properties, native crates and the README. With --capture, also bumps the capture mods version.
# Versions can be explicit or a level (major, minor, patch) applied to the current version.
def main [
    version?: string
    --capture: string
] {
    if $version == null and $capture == null {
        error make {msg: "nothing provided, pass a version, --capture, both"}
    }
    let properties = open --raw gradle.properties | lines | parse '{key}={value}' | transpose -rd
    let version = if $version != null { resolve-version $version $properties.tesseraVersion }
    let capture = if $capture != null { resolve-version $capture $properties.captureVersion }

    if $capture != null {
        replace gradle.properties '(?m)^captureVersion=.*$' $"captureVersion=($capture)"
    }
    if $version == null {
        print $"Capture mods ($capture)"
        return
    }

    replace gradle.properties '(?m)^tesseraVersion=.*$' $"tesseraVersion=($version)"
    for manifest in (glob native/*/Cargo.toml) {
        open $manifest | update package.version $version | to toml | save --force $manifest
    }
    ^cargo update --workspace --offline --manifest-path native/Cargo.toml

    replace README.md 'tessera:tessera:[^"]+"' ('tessera:tessera:' + $version + '"')
    replace README.md '(<artifactId>tessera</artifactId>\s*<version>)[^<]+' ('${1}' + $version)
    replace README.md '(github\.com/xenondevs/tessera", tag = )"[^"]*"' ('${1}"' + $version + '"')

    let minecraft = open gradle/libs.versions.toml | get versions.minecraft
    open --raw README.md | update-compat-table $minecraft $version | save --force README.md

    let capture_note = if $capture != null { $", capture mods ($capture)" } else { "" }
    print $"Tessera ($version) for Minecraft ($minecraft)($capture_note)"
}

def resolve-version [requested: string, current: string]: nothing -> string {
    let current = $current | into semver
    let next = if $requested in [major minor patch] {
        $current | semver bump $requested
    } else {
        $requested | into semver
    }
    if $next < $current { error make {msg: $"($next) is lower than the current ($current)"} }
    $next | into string
}

def replace [file: path, pattern: string, replacement: string] {
    let content = open --raw $file
    if $content !~ $pattern {
        error make {msg: $"($file) has no match for ($pattern)"}
    }
    $content | str replace -r $pattern $replacement | save --force $file
}

def update-compat-table [minecraft: string, version: string]: string -> string {
    let readme = $in
    let header = $readme | parse -r '(?m)^(?P<line>\| Minecraft version +\| Tessera version +\|)$' | get 0?.line
    let top = $readme | parse -r '(?m)^(?P<line>\| `(?P<mc>[^`]+)` +\| `[^`]+` +\|)$' | get 0?
    if $header == null or $top == null {
        error make {msg: "couldnt find readme compat table"}
    }

    let widths = $header | split row '|' | where $it != "" | each { str length }
    let row = $"| ('`' + $minecraft + '`' | fill -w ($widths.0 - 2)) | ('`' + $version + '`' | fill -w ($widths.1 - 2)) |"
    let replacement = if $top.mc == $minecraft { $row } else { $"($row)\n($top.line)" }
    $readme | str replace $top.line $replacement
}
