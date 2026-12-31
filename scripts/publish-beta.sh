#!/usr/bin/env bash
# Called only by the release job after verifying the exact candidate.
set -euo pipefail
[[ $GITHUB_REF == refs/heads/main && $GITHUB_REPOSITORY == kodejeet/lilt ]]
api="repos/$GITHUB_REPOSITORY"
[[ $(gh api "$api/commits/main" --jq .sha) == "$GITHUB_SHA" ]]
assets=candidate/target/release-assets
lookup() {
    gh api "$api/releases?per_page=100" | jq -c --arg tag "$TAG" '.[] | select(.tag_name == $tag)'
}
release=$(lookup)
if [[ -z $release ]]; then
    if git ls-remote --exit-code --tags "https://github.com/$GITHUB_REPOSITORY.git" "refs/tags/$TAG"; then
        echo 'Refusing to replace an existing tag.' >&2
        exit 1
    else
        [[ $? == 2 ]] || exit 1
    fi
    gh release create "$TAG" --target "$GITHUB_SHA" --draft --prerelease \
        --title "Lilt ${TAG#v} Beta" --notes-file "docs/releases/${TAG#v}.md" "$assets"/*
    release=$(lookup)
fi
# A retry may finish a checked draft or redeploy Pages, never replace assets.
jq -e --arg sha "$GITHUB_SHA" '.target_commitish == $sha and .prerelease' <<< "$release"
id=$(jq -er .id <<< "$release")
(cd "$assets" && sha256sum -- *) | sort > "$RUNNER_TEMP/expected"
gh api "$api/releases/$id/assets?per_page=100" |
    jq -r '.[] | ((.digest | ltrimstr("sha256:")) + "  " + .name)' | sort > "$RUNNER_TEMP/actual"
diff -u "$RUNNER_TEMP/expected" "$RUNNER_TEMP/actual"
if jq -e .draft <<< "$release"; then
    gh api -X PATCH "$api/releases/$id" -F draft=false -F prerelease=true --jq .html_url
fi
test "$(gh api "$api/commits/$TAG" --jq .sha)" = "$GITHUB_SHA"
