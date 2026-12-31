#Requires -Version 7.2

# Measure the parity corpus: time (5-run median) and heap per page. The Rust side covers decode, parse and
# extraction of every page plus the synthetic pages; the Python side times decode + parse and extraction.
# The Rust targets write .temp/measure/<version>-rust-time.json and <version>-rust-heap.json (and
# -synthetic.json files), the Python side <version>-python.json; --merge writes <version>-rust.json and the
# merged <version>.json and prints a Markdown table. Needs the fixtures (scripts/fixtures.ps1): their
# index.json lists the pages. Run it by hand; the numbers depend on the machine. The Rust targets take about
# 5 minutes and need about 1 GB of heap for the synthetic pages.

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

if (Test-Path Variable:PSNativeCommandUseErrorActionPreference) {
    $PSNativeCommandUseErrorActionPreference = $false
}

$ScriptName = 'measure.ps1'
$DockerImage = 'trafilatura-measure'
# Pages listed one per line in the table when --only is used; without it, totals only
$TableRows = 15

function Fail {
    param([Parameter(Mandatory = $true)][string]$Message)
    $Host.UI.WriteErrorLine("$ScriptName`: $Message")
    Remove-Item Env:TRAFILATURA_MEASURE_OPTIN, Env:TRAFILATURA_MEASURE_TREE -ErrorAction SilentlyContinue
    exit 1
}

function Show-Usage {
    @"
Usage: scripts/$ScriptName [--upstream PATH] [--docker] [--only SUBSTRING] [--threads-native] [--callgrind] [--dhat] [--optin] [--arena] [--rusty-xml]

Runs tests/measure_time.rs and tests/measure_heap.rs (release build, features __internals and decompress; two binaries,
because the dhat allocator of the heap one would slow the timings), then tools/parity (parity.measure) against
the upstream checkout at PATH, then merges both into .temp/measure/<version>.json. The Python side runs
in the same place as the Rust side: natively on Linux, in one Linux container (scripts/measure.Dockerfile)
elsewhere, so both sides always share a system. Absolute numbers still depend on the machine.

  --upstream PATH  Upstream git checkout. Default: `$env:TRAFILATURA_UPSTREAM, else ../trafilatura.
  --docker         Run both sides in the container even on Linux. On a Linux host the container runs as root, so
                   it leaves the .temp/measure outputs owned by root.
  --only SUBSTRING Keep pages whose upstream path contains SUBSTRING.
  --threads-native Run only tests/measure_threads.rs, natively: no Python side, no merge, and never in the
                   container, even off Linux or with --docker. Writes .temp/measure/<version>-rust-threads.json.
                   Cannot be combined with --only.
  --callgrind      Run only tests/measure_ir.rs under valgrind --tool=callgrind, always in the container, with no
                   Python side and no merge. One dump per extraction goes to .temp/measure/callgrind/callgrind.out.*
                   (cleared first) and the list of calls, in dump order, to .temp/measure/<version>-rust-ir-pages.json;
                   parity.measure_ir then writes the per-page counts to .temp/measure/<version>-rust-ir.json.
                   --only takes synthetic:<name> to run one synthetic page, or group:short_txt / group:non_latin / group:small_input to
                   run that page group. The release build keeps line tables.
  --dhat           Run only tests/measure_heap.rs with one dhat profile per profiled call, always in the container,
                   with no time or heap file, no Python side and no merge. Needs --only. The profiles go to
                   .temp/measure/dhat/<slug of --only>/ (that folder is cleared first; the slug replaces each
                   character outside A-Za-z0-9._ with _) and parity.dhat_shares writes the frame shares to
                   .temp/measure/dhat/<slug>-shares.json. --only takes @sample, group:short_txt, group:non_latin, group:small_input,
                   or a substring of the page source.
  --optin          Run only tests/measure_heap.rs with TRAFILATURA_MEASURE_OPTIN=1: the opt-in sets meta_txt,
                   links_html, tei and xml, with a digest each, go to .temp/measure/<version>-rust-heap-optin.json
                   (cleared first); no time file is touched, and there is no Python side and no merge. Compare two
                   such runs with python -m parity.measure --compare-optin DIR (DIR/base and DIR/head each hold
                   the file).
  --arena         Run only tests/measure_arena.rs, always in the container, with no Python side and no merge: the
                   size of a DOM node, nodes per input byte over the corpus and the arena reallocations of a parse go
                   to .temp/measure/<version>-rust-arena.json (cleared first). No time or heap file is touched.
                   Cannot be combined with --only.
  --rusty-xml      Run the Rust side under Parser::RustyXml (feature rusty_xml), with no Python side and no
                   merge: the files are .temp/measure/<version>-rusty_xml-*.json and the default parser's stay as
                   they are. Goes alone or with --dhat (its folder ends in -rusty_xml) or --optin.
  -h, --help       Show this message.
"@
}

$RepoRoot = Split-Path -Parent $PSScriptRoot
$Upstream = if ($env:TRAFILATURA_UPSTREAM) { $env:TRAFILATURA_UPSTREAM } else { Join-Path $RepoRoot '../trafilatura' }
$UseDocker = $false
$ThreadsNative = $false
$Callgrind = $false
$Dhat = $false
$Optin = $false
$Arena = $false
$RustyXml = $false
$Only = ''
for ($Index = 0; $Index -lt $args.Count; $Index++) {
    switch ($args[$Index]) {
        { $_ -in '-h', '--help' } { Show-Usage; exit 0 }
        '--upstream' {
            if ($Index + 1 -ge $args.Count) { Fail '--upstream needs a value' }
            $Index++
            $Upstream = $args[$Index]
        }
        '--docker' { $UseDocker = $true }
        '--only' {
            if ($Index + 1 -ge $args.Count) { Fail '--only needs a value' }
            $Index++
            $Only = $args[$Index]
        }
        '--threads-native' { $ThreadsNative = $true }
        '--callgrind' { $Callgrind = $true }
        '--dhat' { $Dhat = $true }
        '--optin' { $Optin = $true }
        '--arena' { $Arena = $true }
        '--rusty-xml' { $RustyXml = $true }
        default { Fail "unknown argument: $($args[$Index])" }
    }
}

if ($ThreadsNative -and $Only) { Fail '--threads-native measures the corpus sample only; it cannot take --only' }
if (@($Callgrind, $Dhat, $Optin, $Arena, $ThreadsNative).Where({ $_ }).Count -gt 1) {
    Fail '--callgrind, --dhat, --optin, --arena and --threads-native each run one target; pick one'
}
if ($Arena -and $Only) { Fail '--arena measures the whole corpus; it cannot take --only' }
if ($Dhat -and -not $Only) { Fail '--dhat needs --only: it writes one profile per profiled call' }
if ($Only.StartsWith('group:') -and -not ($Callgrind -or $Dhat)) {
    Fail "--only ${Only}: group selections are accepted by --dhat and --callgrind only"
}

if ($RustyXml -and ($Callgrind -or $Arena -or $ThreadsNative)) {
    Fail '--rusty-xml measures time and heap; it goes alone or with --dhat or --optin'
}

Set-Location $RepoRoot
if (-not (Test-Path (Join-Path $Upstream 'trafilatura/utils.py'))) { Fail "$Upstream is not an upstream trafilatura checkout" }
$Upstream = (Resolve-Path $Upstream).Path
$null = New-Item -ItemType Directory -Force '.temp/measure'
$OnlyArgs = if ($Only) { @('--only', $Only) } else { @() }
$Rows = if ($Only) { $TableRows } else { 0 }
$ModeArgs = @(if ($Callgrind) { '--callgrind' } elseif ($Dhat) { '--dhat' } elseif ($Optin) { '--optin' } elseif ($Arena) { '--arena' })
if ($Optin) { $env:TRAFILATURA_MEASURE_OPTIN = '1' }
# Set from the flag alone: an inherited value would put a default run under another parser
$Features = '__internals,decompress'
Remove-Item Env:TRAFILATURA_MEASURE_PARSER -ErrorAction SilentlyContinue
if ($RustyXml) {
    $ModeArgs += '--rusty-xml'
    $Features = "$Features,rusty_xml"
}
# The tree the numbers come from, for parity.measure --check-digests --tree. This script never runs inside the
# container, so it always sets the variable; the container takes it through -e
$TreeId = (git rev-parse 'HEAD^{tree}')
if ($LASTEXITCODE -ne 0) { Fail 'git rev-parse HEAD^{tree} failed' }
$TreeStatus = git status --porcelain --untracked-files=no
if ($LASTEXITCODE -ne 0) { Fail 'git status failed' }
if ($TreeStatus) { $TreeId = "$TreeId-dirty" }
$env:TRAFILATURA_MEASURE_TREE = $TreeId

# Thread scaling runs here, before the container branch: it is never re-run in Docker
if ($ThreadsNative) {
    [Console]::Error.WriteLine('== Rust: thread scaling over the corpus sample (native) ==')
    $env:TRAFILATURA_UPSTREAM = $Upstream
    $env:TRAFILATURA_MEASURE = '1'
    try {
        cargo test --locked --release --features __internals,decompress --test measure_threads -- --nocapture 2>&1 | ForEach-Object { [Console]::Error.WriteLine($_) }
        if ($LASTEXITCODE -ne 0) { Fail 'the thread-scaling measurement failed' }
    } finally {
        Remove-Item Env:TRAFILATURA_MEASURE, Env:TRAFILATURA_MEASURE_TREE -ErrorAction SilentlyContinue
    }
    exit 0
}

if ($UseDocker -or $Callgrind -or $Dhat -or $Arena -or -not $IsLinux) {
    if (-not (Get-Command docker -ErrorAction SilentlyContinue)) { Fail 'docker is required on this platform (or run on Linux)' }
    try {
        docker build -f (Join-Path $PSScriptRoot 'measure.Dockerfile') -t $DockerImage $PSScriptRoot 2>&1 | ForEach-Object { [Console]::Error.WriteLine($_) }
        if ($LASTEXITCODE -ne 0) { Fail "docker build of $DockerImage failed" }
        # The target dir, cargo registry and uv cache live in named volumes: they survive --rm and keep a Linux
        # target dir out of the host checkout
        docker run --rm `
            -v "${RepoRoot}:/work" `
            -v "${Upstream}:/upstream:ro" `
            -v trafilatura-measure-target:/work/target `
            -v trafilatura-measure-cargo:/usr/local/cargo/registry `
            -v trafilatura-measure-uv:/root/.cache/uv `
            -e TRAFILATURA_MEASURE_RUNTIME=docker -e TRAFILATURA_UPSTREAM=/upstream -e TRAFILATURA_MEASURE_DHAT -e TRAFILATURA_MEASURE_OPTIN -e TRAFILATURA_MEASURE_TREE -e CARGO_PROFILE_RELEASE_CODEGEN_UNITS -e CARGO_PROFILE_RELEASE_LTO `
            -e UV_PROJECT_ENVIRONMENT=/tmp/venv -e UV_LINK_MODE=copy -e PYTHONDONTWRITEBYTECODE=1 `
            -w /work $DockerImage `
            scripts/measure.sh @ModeArgs @OnlyArgs
        $ContainerExit = $LASTEXITCODE
        exit $ContainerExit
    } finally {
        Remove-Item Env:TRAFILATURA_MEASURE_OPTIN, Env:TRAFILATURA_MEASURE_TREE -ErrorAction SilentlyContinue
    }
}

if ($Optin) {
    [Console]::Error.WriteLine('== Rust: opt-in heap sets ==')
    if (-not $RustyXml) { Remove-Item -Path '.temp/measure/*-rust-heap-optin*.json' -ErrorAction SilentlyContinue }
    $env:TRAFILATURA_UPSTREAM = $Upstream
    $env:TRAFILATURA_MEASURE = '1'
    $env:TRAFILATURA_MEASURE_ONLY = $Only
    if ($RustyXml) { $env:TRAFILATURA_MEASURE_PARSER = 'rusty_xml' }
    try {
        cargo test --locked --release --features $Features --test measure_heap -- --nocapture 2>&1 | ForEach-Object { [Console]::Error.WriteLine($_) }
        if ($LASTEXITCODE -ne 0) { Fail 'the opt-in run of measure_heap failed' }
    } finally {
        Remove-Item Env:TRAFILATURA_MEASURE, Env:TRAFILATURA_MEASURE_ONLY, Env:TRAFILATURA_MEASURE_OPTIN, Env:TRAFILATURA_MEASURE_PARSER, Env:TRAFILATURA_MEASURE_TREE -ErrorAction SilentlyContinue
    }
    exit 0
}

if ($Arena) {
    [Console]::Error.WriteLine('== Rust: arena facts of the DOM ==')
    Remove-Item -Path '.temp/measure/*-rust-arena.json' -ErrorAction SilentlyContinue
    $env:TRAFILATURA_UPSTREAM = $Upstream
    $env:TRAFILATURA_MEASURE = '1'
    try {
        cargo test --locked --release --features __internals,decompress --test measure_arena -- --nocapture 2>&1 | ForEach-Object { [Console]::Error.WriteLine($_) }
        if ($LASTEXITCODE -ne 0) { Fail 'the run of measure_arena failed' }
    } finally {
        Remove-Item Env:TRAFILATURA_MEASURE, Env:TRAFILATURA_MEASURE_TREE -ErrorAction SilentlyContinue
    }
    exit 0
}

[Console]::Error.WriteLine('== Rust: load_html and extract over the corpus (time, then heap) ==')
# A partial run must not leave the last full run's time files for --check-digests to compare
if (-not $RustyXml) { Remove-Item -Path '.temp/measure/*-rust-time*.json' -ErrorAction SilentlyContinue }
$env:TRAFILATURA_UPSTREAM = $Upstream
$env:TRAFILATURA_MEASURE = '1'
$env:TRAFILATURA_MEASURE_ONLY = $Only
if ($RustyXml) { $env:TRAFILATURA_MEASURE_PARSER = 'rusty_xml' }
try {
    cargo test --locked --release --features $Features --test measure_time --test measure_heap -- --nocapture 2>&1 | ForEach-Object { [Console]::Error.WriteLine($_) }
    if ($LASTEXITCODE -ne 0) { Fail 'the Rust measurement failed' }
} finally {
    Remove-Item Env:TRAFILATURA_MEASURE, Env:TRAFILATURA_MEASURE_ONLY, Env:TRAFILATURA_MEASURE_PARSER, Env:TRAFILATURA_MEASURE_TREE -ErrorAction SilentlyContinue
}
# Upstream has one parser: nothing to set the rusty_xml figures against
if ($RustyXml) { exit 0 }

[Console]::Error.WriteLine('== Python: upstream load_html and extract ==')
uv run --frozen --no-dev --directory tools/parity python -m parity.measure --upstream $Upstream --out "$RepoRoot/.temp/measure" @OnlyArgs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
uv run --frozen --no-dev --directory tools/parity python -m parity.measure --merge --out "$RepoRoot/.temp/measure" --rows $Rows
exit $LASTEXITCODE
