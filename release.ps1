#Requires -Version 7.4
<#
.SYNOPSIS
  Release helper for FreshWin.
.DESCRIPTION
  main is protected, so a release takes two runs:
    ./release.ps1 0.1.0   open a PR that bumps the version
    ./release.ps1 -Tag    after the PR is merged, tag main and push the tag
  Pushing the tag starts .github/workflows/release.yaml.
  The release commit and the tag are signed with whatever key git is set up to use.
#>
[CmdletBinding(DefaultParameterSetName = 'Prepare')]
param(
    [Parameter(Mandatory, Position = 0, ParameterSetName = 'Prepare')]
    [string]$Version,

    [Parameter(Mandatory, ParameterSetName = 'Tag')]
    [switch]$Tag
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true   # a failing git, cargo or gh call stops the script

if (-not (Get-Command gh -ErrorAction Ignore))
{
    throw 'GitHub CLI (gh) is required.'
}
Set-Location (git rev-parse --show-toplevel)

$CrateName = 'fwin-cli'

function Get-CrateVersion
{
    $json = cargo metadata --format-version 1 --no-deps
    ($json | ConvertFrom-Json).packages | Where-Object name -eq $CrateName | ForEach-Object version
}

function Set-CrateVersion([string]$New)
{
    # In the root Cargo.toml, the only line starting with `version =` is the [workspace.package] one.
    $path = Resolve-Path Cargo.toml
    $text = [regex]::new('(?m)^version = "[^"]*"').Replace((Get-Content $path -Raw), "version = `"$New`"", 1)
    Set-Content $path $text -NoNewline
}

function Confirm-Action([string]$Question)
{
    if ((Read-Host "$Question (y/N)") -ne 'y')
    {
        throw 'Aborted.'
    }
}

# Fail early if signing is broken (key, agent, passphrase) rather than halfway through.
# commit-tree writes an unreferenced commit object, so no branch or tag is touched.
function Assert-CanSign
{
    $PSNativeCommandUseErrorActionPreference = $false   # only for this function: we check the exit code ourselves
    $null = git commit-tree -S 'HEAD^{tree}' -m 'signing check'
    if ($LASTEXITCODE -ne 0)
    {
        throw 'Signing failed. Check user.signingkey, gpg.format and your gpg or ssh agent.'
    }
}

# Clean tree, main up to date with origin, nothing unpushed.
function Sync-Main
{
    if (git status --porcelain)
    {
        throw 'Working tree is not clean.'
    }
    git fetch origin --tags --prune --quiet
    git switch main --quiet
    git pull --ff-only --quiet
    if ((git rev-parse HEAD) -ne (git rev-parse origin/main))
    {
        throw 'Local main has commits that are not on origin/main.'
    }
}

# Run 1: bump the version on a release branch and open a PR.
function Start-Release([string]$New)
{
    $New = $New -replace '^v', ''
    $number = '(?:0|[1-9][0-9]*)'
    $identifier = '(?:0|[1-9][0-9]*|[0-9]*[A-Za-z-][0-9A-Za-z-]*)'
    if ($New -notmatch "^$number\.$number\.$number(?:-$identifier(?:\.$identifier)*)?$")
    {
        throw "'$New' is not a SemVer version like 1.2.3 or 1.2.3-rc.1."
    }

    Sync-Main

    $current = Get-CrateVersion
    $tag = "v$New"
    $branch = "release/$tag"
    if ($New -ceq $current)
    {
        throw "Version is already $current."
    }
    if (git tag --list $tag)
    {
        throw "Tag $tag already exists."
    }
    if (git branch --list $branch)
    {
        throw "Branch $branch already exists locally."
    }
    if (git ls-remote origin "refs/heads/$branch")
    {
        throw "Branch $branch already exists on origin."
    }
    Assert-CanSign

    Confirm-Action "Release $current -> $New (PR from $branch)?"

    $created = $false   # only clean up a branch this run created itself
    try
    {
        git switch -c $branch --quiet
        $created = $true
        Set-CrateVersion $New
        if ((Get-CrateVersion) -cne $New)
        {
            throw 'Could not update the version in Cargo.toml.'
        }
        cargo update --workspace --quiet   # refresh Cargo.lock without touching dependencies
        git add Cargo.toml Cargo.lock
        git commit -S -m "chore(release): $tag" --quiet
        git push -u origin $branch --quiet
        gh pr create --label release --base main --title "chore(release): $tag" --body "Bump version to $New."
    }
    catch
    {
        if ($created)
        {
            # Put everything back so the command can simply be run again.
            $PSNativeCommandUseErrorActionPreference = $false
            git switch --force main --quiet
            git branch -D $branch --quiet
            Write-Warning "Release failed and local changes were undone. If $branch was already pushed: git push origin --delete $branch"
        }
        throw
    }

    git switch main --quiet
    Write-Host 'Merge the PR, then run: ./release.ps1 -Tag'
}

# Run 2: tag the merged release commit on main and push the tag.
function Publish-Tag
{
    Sync-Main

    $tag = "v$( Get-CrateVersion )"
    if (git tag --list $tag)
    {
        throw "Tag $tag already exists."
    }

    # Find the release commit among the latest ones (a squash merge appends " (#123)").
    # -cmatch: prerelease identifiers are case-sensitive in SemVer (rc.1 != RC.1).
    $subject = "chore(release): $tag"
    $pattern = "^[0-9a-f]+\|$([regex]::Escape($subject) )( \(#[0-9]+\))?$"
    $recent = git log -n 20 --format='%H|%s'
    $line = $recent | Where-Object { $_ -cmatch $pattern } | Select-Object -First 1
    if (-not $line)
    {
        throw "No '$subject' commit in the last 20 commits on main. Merge the release PR first."
    }
    $sha = $line.Split('|')[0]
    $short = $sha.Substring(0, 7)

    if ((gh run list --workflow ci.yaml --commit $sha --status success --json databaseId --jq length) -eq 0)
    {
        throw "CI has not passed on $short yet."
    }
    Assert-CanSign

    Confirm-Action "Tag $short as $tag and push it (this starts the release)?"

    git tag --sign $tag $sha -m $tag
    git push origin $tag

    # A squash-merged branch never counts as merged, so git won't delete it for us.
    if (git branch --list "release/$tag")
    {
        git branch -D "release/$tag" --quiet
    }
}

if ($Tag)
{
    Publish-Tag
}
else
{
    Start-Release $Version
}