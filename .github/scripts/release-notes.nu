# Generates Release notes from a tag (without signature block) + "Full Changelog" compare link.
def main [repo: string, tag: string] {
    let ref = gh api $"repos/($repo)/git/ref/tags/($tag)" | from json
    let description = if $ref.object.type == "tag" {
        gh api $"repos/($repo)/git/tags/($ref.object.sha)" --jq .message
            | lines
            | take until {|line| $line starts-with "-----BEGIN " }
            | str join "\n"
            | str trim
    } else { "" }
    let changelog = gh api $"repos/($repo)/releases/generate-notes" -f $"tag_name=($tag)" --jq .body
        | lines
        | where $it starts-with "**Full Changelog**"
        | str join "\n"
    [$description $changelog] | where $it != "" | str join "\n\n"
}
