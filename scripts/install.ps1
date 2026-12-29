param(
    [ValidatePattern('^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$')]
    [string]$Version = "__AIGENT_HIVE_PRODUCT_VERSION__",
    [ValidatePattern('^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-test(\.[1-9][0-9]*)?)?$')]
    [string]$PackageVersion = "__AIGENT_HIVE_PACKAGE_VERSION__",
    [string]$Prefix = "$env:LOCALAPPDATA\AigentHive",
    [switch]$DeferLockedBackup
)

$ErrorActionPreference = "Stop"
$AuthorizedSignerThumbprint = "__AIGENT_HIVE_WINDOWS_CERTIFICATE_THUMBPRINT__"
$ExpectedArchiveSha256 = "__AIGENT_HIVE_SHA256_X86_64_PC_WINDOWS_MSVC__"
if ($AuthorizedSignerThumbprint -like "__AIGENT_HIVE_*") {
    $AuthorizedSignerThumbprint = ""
}
if (
    $AuthorizedSignerThumbprint -ne "" -and
    $AuthorizedSignerThumbprint -notmatch '^[0-9A-F]{40}$'
) {
    throw "installer does not contain an authorized Windows signer identity"
}
if ($ExpectedArchiveSha256 -notmatch '^[0-9a-f]{64}$') {
    throw "installer does not contain the release archive SHA-256"
}
if (-not [Environment]::Is64BitOperatingSystem) {
    throw "Aigent Hive supports Windows x86_64 only"
}
if (
    $PackageVersion -ne $Version -and
    $PackageVersion -notmatch ('^' + [regex]::Escape($Version) + '-test(\.[1-9][0-9]*)?$')
) {
    throw "PackageVersion must equal Version or use Version-test[.N]"
}

function Test-HiveVersionOutput {
    # The sentence `hive --version` prints. Programs older than 0.17.0-test.34 have nothing
    # else to read, and 0.16.1 and later print it in the user's language (OV170-362). So only the
    # name, version, revision, and date decide; the words around them may be in any language.
    param(
        [AllowEmptyString()]
        [string]$Output,
        [Parameter(Mandatory = $true)]
        [string]$ExpectedVersion,
        [Parameter(Mandatory = $true)]
        [string]$ExpectedPackageVersion
    )

    $label = [regex]::Escape($ExpectedVersion)
    if ($ExpectedPackageVersion -ne $ExpectedVersion) {
        $label += "-test"
        if ($ExpectedPackageVersion -ne "${ExpectedVersion}-test") {
            $revision = $ExpectedPackageVersion.Substring(("${ExpectedVersion}-test.").Length)
            $label += " #" + [regex]::Escape($revision)
        }
        $label += " " + [regex]::Escape([char]0x00B7) + " [^()\r\n]+"
    }
    return $Output -cmatch (
        "^AIgent Hive v" + $label + " \([^()\r\n]+ [0-9]{4}-[0-9]{2}-[0-9]{2}\)$"
    )
}

function Test-HiveBinaryVersion {
    # `hive --version --output json` is the same in every language (OV170-362). An older
    # program refuses it with an error result, so its version sentence is read instead.
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path,
        [Parameter(Mandatory = $true)]
        [string]$ExpectedVersion,
        [Parameter(Mandatory = $true)]
        [string]$ExpectedPackageVersion
    )

    # Windows PowerShell 5.1 turns redirected native stderr into a terminating error under Stop.
    $ErrorActionPreference = "Continue"
    # Hive prints UTF-8; decode it exactly, then restore the caller's console encoding.
    $previousOutputEncoding = [Console]::OutputEncoding
    try {
        [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
        $machineOutput = (& $Path --version --output json 2>$null) -join "`n"
        $result = $null
        if ($LASTEXITCODE -eq 0) {
            try { $result = $machineOutput | ConvertFrom-Json -ErrorAction Stop } catch { $result = $null }
        }
        if ($null -ne $result -and $result.code -ceq "hive.version") {
            return (
                $result.data.product_version -ceq $ExpectedVersion -and
                $result.data.package_version -ceq $ExpectedPackageVersion
            )
        }
        $sentence = (& $Path --version 2>$null) -join "`n"
        return $LASTEXITCODE -eq 0 -and (Test-HiveVersionOutput `
            -Output $sentence `
            -ExpectedVersion $ExpectedVersion `
            -ExpectedPackageVersion $ExpectedPackageVersion
        )
    } finally {
        [Console]::OutputEncoding = $previousOutputEncoding
    }
}

function Get-FileSha256 {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path
    )

    $stream = [IO.File]::Open(
        $Path,
        [IO.FileMode]::Open,
        [IO.FileAccess]::Read,
        [IO.FileShare]::Read
    )
    try {
        $algorithm = [Security.Cryptography.SHA256]::Create()
        try {
            $digest = $algorithm.ComputeHash($stream)
        }
        finally {
            $algorithm.Dispose()
        }
    }
    finally {
        $stream.Dispose()
    }
    return [BitConverter]::ToString($digest).Replace("-", "").ToLowerInvariant()
}

function Assert-SafeDirectoryChain {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Path
    )

    $fullPath = [IO.Path]::GetFullPath($Path)
    $pathRoot = [IO.Path]::GetPathRoot($fullPath)
    if ([string]::IsNullOrEmpty($pathRoot)) {
        throw "install path contains a reparse point or non-directory"
    }
    $currentPath = $pathRoot
    $relativePath = $fullPath.Substring($pathRoot.Length)
    $components = $relativePath.Split(
        [char[]]@([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar),
        [System.StringSplitOptions]::RemoveEmptyEntries
    )
    foreach ($component in $components) {
        if ($component -eq "." -or $component -eq "..") {
            throw "install path contains a reparse point or non-directory"
        }
        $currentPath = [IO.Path]::Combine($currentPath, $component)
        $item = Get-Item -LiteralPath $currentPath -Force -ErrorAction SilentlyContinue
        if ($null -eq $item) {
            New-Item -ItemType Directory -Path $currentPath -ErrorAction Stop | Out-Null
            $item = Get-Item -LiteralPath $currentPath -Force -ErrorAction Stop
        }
        if (
            -not $item.PSIsContainer -or
            ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)
        ) {
            throw "install path contains a reparse point or non-directory"
        }
    }
}

function Get-ValidatedDirectReceipt {
    param(
        [Parameter(Mandatory = $true)]
        [string]$ReceiptPath
    )

    $receiptItem = Get-Item -LiteralPath $ReceiptPath -Force -ErrorAction SilentlyContinue
    if (
        $null -eq $receiptItem -or
        $receiptItem.PSIsContainer -or
        ($receiptItem.Attributes -band [IO.FileAttributes]::ReparsePoint)
    ) {
        throw "existing hive binary is not owned by the direct installer"
    }
    $receipt = Get-Content -LiteralPath $ReceiptPath -Raw | ConvertFrom-Json
    $expectedProperties = @(
        "artifact_sha256",
        "owner",
        "package_version",
        "product",
        "schema_version",
        "version"
    )
    $actualProperties = @($receipt.PSObject.Properties.Name | Sort-Object)
    if (
        (Compare-Object $expectedProperties $actualProperties) -or
        $receipt.schema_version -ne 1 -or
        $receipt.owner -ne "direct" -or
        $receipt.product -ne "aigent-hive" -or
        $receipt.version -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$' -or
        (
            $receipt.package_version -ne $receipt.version -and
            $receipt.package_version -notmatch (
                '^' + [regex]::Escape($receipt.version) + '-test(\.[1-9][0-9]*)?$'
            )
        ) -or
        $receipt.artifact_sha256 -notmatch '^sha256:[0-9a-f]{64}$'
    ) {
        throw "existing hive binary is not owned by the direct installer"
    }
    return $receipt
}

function Assert-ExistingDirectInstall {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Destination,
        [Parameter(Mandatory = $true)]
        [string]$ReceiptPath
    )

    $destinationItem = Get-Item -LiteralPath $Destination -Force -ErrorAction SilentlyContinue
    $receiptItem = Get-Item -LiteralPath $ReceiptPath -Force -ErrorAction SilentlyContinue
    if ($null -eq $destinationItem -and $null -eq $receiptItem) {
        return
    }
    if ($null -eq $destinationItem -or $null -eq $receiptItem) {
        throw "existing hive binary is not owned by the direct installer"
    }
    if (
        $destinationItem.PSIsContainer -or
        $receiptItem.PSIsContainer -or
        ($destinationItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        ($receiptItem.Attributes -band [IO.FileAttributes]::ReparsePoint)
    ) {
        throw "existing hive binary is not owned by the direct installer"
    }
    $priorReceipt = Get-ValidatedDirectReceipt -ReceiptPath $ReceiptPath
    $priorDigest = Get-FileSha256 -Path $Destination
    if (
        $priorReceipt.artifact_sha256 -ne "sha256:$priorDigest"
    ) {
        throw "existing hive binary is not owned by the direct installer"
    }
    if (-not (Test-HiveBinaryVersion `
        -Path $Destination `
        -ExpectedVersion $priorReceipt.version `
        -ExpectedPackageVersion $priorReceipt.package_version
    )) {
        throw "existing hive binary is not owned by the direct installer"
    }
}

function Move-PendingReplacementRecord {
    # A pending replacement whose retired image is still locked must not block a newer install
    # (upgrade contract U1, OV170-088). The record is set aside unchanged; Hive removes the
    # retired image it names later, once that image is unlocked and still matches.
    param([Parameter(Mandatory = $true)][string]$SharePath)
    $recordPath = [IO.Path]::Combine($SharePath, 'replacement-pending.json')
    $recordItem = Get-Item -LiteralPath $recordPath -Force -ErrorAction SilentlyContinue
    if ($null -eq $recordItem) { return }
    if ($recordItem.PSIsContainer -or ($recordItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'pending replacement record is not a regular file'
    }
    $retiredPath = [IO.Path]::Combine($SharePath, 'replacement-retired')
    # Creates the folder and refuses links in its chain.
    Assert-SafeDirectoryChain -Path $retiredPath
    $target = [IO.Path]::Combine($retiredPath, ([Guid]::NewGuid().ToString('N') + '.json'))
    [IO.File]::Move($recordPath, $target)
}

function New-DirectReplacementRecord {
    param([string]$Destination,[string]$Backup,[string]$BeforeDigest,[string]$AfterDigest,[string]$Package,[string]$Identity)
    if ($Identity -notmatch '^sha256:[0-9a-f]{64}$') { throw 'direct replacement prefix identity is missing' }
    $prefixPath = Split-Path -Parent (Split-Path -Parent $Destination)
    $sharePath = [IO.Path]::Combine($prefixPath, 'share\aigent-hive')
    Assert-SafeDirectoryChain -Path $sharePath
    $previous = Get-ValidatedDirectReceipt -ReceiptPath ([IO.Path]::Combine($sharePath, 'install-receipt.json'))
    if ((Split-Path -Leaf $Destination) -ne 'hive.exe' -or $previous.artifact_sha256 -ne "sha256:$BeforeDigest") {
        throw 'retired image does not match the owned direct installation'
    }
    $recordPath = [IO.Path]::Combine($sharePath, 'replacement-pending.json')
    Move-PendingReplacementRecord -SharePath $sharePath
    $temporary = [IO.Path]::Combine($sharePath, ('.replacement-record-' + [Guid]::NewGuid().ToString('N')))
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes((@{
        schema_version=1; prefix_identity=$Identity; backup_name=(Split-Path -Leaf $Backup)
        before_sha256="sha256:$BeforeDigest"; after_sha256="sha256:$AfterDigest"
        before_package_version=$previous.package_version; after_package_version=$Package
    } | ConvertTo-Json -Compress))
    try {
        $stream=[IO.File]::Open($temporary,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        try { $stream.Write($bytes,0,$bytes.Length); $stream.Flush($true) } finally { $stream.Dispose() }
        Move-InstallFile -Source $temporary -Destination $recordPath -Replace $false
    } finally {
        if(Test-Path -LiteralPath $temporary){Remove-Item -LiteralPath $temporary -Force}
    }
}

function Move-InstallFile {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Source,
        [Parameter(Mandatory = $true)]
        [string]$Destination,
        [Parameter(Mandatory = $true)]
        [bool]$Replace,
        [string]$DeferredPackageVersion = '',
        [string]$DeferredPrefixIdentity = ''
    )

    $sourceItem = Get-Item -LiteralPath $Source -Force -ErrorAction Stop
    $destinationItem = Get-Item `
        -LiteralPath $Destination `
        -Force `
        -ErrorAction SilentlyContinue
    if (
        $sourceItem.PSIsContainer -or
        ($sourceItem.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        (
            $null -ne $destinationItem -and (
                $destinationItem.PSIsContainer -or
                ($destinationItem.Attributes -band [IO.FileAttributes]::ReparsePoint)
            )
        )
    ) {
        throw "install file target is not a regular leaf"
    }
    if ($Replace -and $null -ne $destinationItem) {
        $deferred = $DeferredPackageVersion -ne ''
        if ($deferred) {
            if ((Split-Path -Leaf $Destination) -ne 'hive.exe' -or
                (Split-Path -Leaf (Split-Path -Parent $Destination)) -ne 'bin') {
                throw 'deferred replacement must target the owned bin/hive.exe'
            }
            $beforeDigest=Get-FileSha256 -Path $Destination
            $afterDigest=Get-FileSha256 -Path $Source
            if ($beforeDigest -eq $afterDigest) {
                throw 'deferred replacement requires different verified program bytes'
            }
        }
        $destinationDirectory = Split-Path -Parent $Destination
        $backup = [IO.Path]::Combine($destinationDirectory, (
            ".hive-replace-backup-" + [Guid]::NewGuid().ToString("N")
        ))
        if ($deferred) {
            New-DirectReplacementRecord -Destination $Destination -Backup $backup `
                -BeforeDigest $beforeDigest -AfterDigest $afterDigest -Package $DeferredPackageVersion -Identity $DeferredPrefixIdentity
        }
        [IO.File]::Replace($Source, $Destination, $backup)
        $backupItem = Get-Item -LiteralPath $backup -Force -ErrorAction SilentlyContinue
        # The automatic cleanup of another Hive command may already have removed the old file.
        if ($null -eq $backupItem) { return }
        if (
            $backupItem.PSIsContainer -or
            ($backupItem.Attributes -band [IO.FileAttributes]::ReparsePoint)
        ) {
            throw "install replacement backup is not a regular leaf"
        }
        try { Remove-Item -LiteralPath $backup -Force }
        catch [Management.Automation.ItemNotFoundException] { return }
        catch [UnauthorizedAccessException] {
            if (-not $deferred) { throw }
            # The exact recorded image is removed after its caller exits.
            # Do not turn any other filesystem failure into success.
        }
    } else {
        [IO.File]::Move($Source, $Destination)
    }
}

function Repair-PendingDirectInstall {
    param(
        [Parameter(Mandatory = $true)]
        [string]$Destination,
        [Parameter(Mandatory = $true)]
        [string]$ReceiptPath,
        [Parameter(Mandatory = $true)]
        [string]$PendingReceiptPath
    )

    $pendingItem = Get-Item -LiteralPath $PendingReceiptPath -Force -ErrorAction SilentlyContinue
    if ($null -eq $pendingItem) {
        return
    }
    $destinationDirectory = Split-Path -Parent $Destination
    $receiptDirectory = Split-Path -Parent $ReceiptPath
    Assert-SafeDirectoryChain -Path $destinationDirectory
    Assert-SafeDirectoryChain -Path $receiptDirectory
    $pendingReceipt = Get-ValidatedDirectReceipt -ReceiptPath $PendingReceiptPath
    $destinationItem = Get-Item -LiteralPath $Destination -Force -ErrorAction SilentlyContinue
    $receiptItem = Get-Item -LiteralPath $ReceiptPath -Force -ErrorAction SilentlyContinue
    if (
        $null -ne $destinationItem -and
        -not $destinationItem.PSIsContainer -and
        -not ($destinationItem.Attributes -band [IO.FileAttributes]::ReparsePoint)
    ) {
        $destinationDigest = Get-FileSha256 -Path $Destination
        if ($pendingReceipt.artifact_sha256 -eq "sha256:$destinationDigest") {
            if ($null -ne $receiptItem) {
                Get-ValidatedDirectReceipt -ReceiptPath $ReceiptPath | Out-Null
            }
            Assert-SafeDirectoryChain -Path $destinationDirectory
            Assert-SafeDirectoryChain -Path $receiptDirectory
            Move-InstallFile `
                -Source $PendingReceiptPath `
                -Destination $ReceiptPath `
                -Replace $true
            return
        }
    }
    if ($null -ne $destinationItem -and $null -ne $receiptItem) {
        $priorReceipt = Get-ValidatedDirectReceipt -ReceiptPath $ReceiptPath
        if (
            -not $destinationItem.PSIsContainer -and
            -not ($destinationItem.Attributes -band [IO.FileAttributes]::ReparsePoint)
        ) {
            $destinationDigest = Get-FileSha256 -Path $Destination
            if ($priorReceipt.artifact_sha256 -eq "sha256:$destinationDigest") {
                Assert-SafeDirectoryChain -Path $destinationDirectory
                Assert-SafeDirectoryChain -Path $receiptDirectory
                Remove-Item -LiteralPath $PendingReceiptPath -Force
                return
            }
        }
    }
    if ($null -eq $destinationItem -and $null -eq $receiptItem) {
        Assert-SafeDirectoryChain -Path $destinationDirectory
        Assert-SafeDirectoryChain -Path $receiptDirectory
        Remove-Item -LiteralPath $PendingReceiptPath -Force
        return
    }
    throw "existing hive install transaction is not recoverable"
}

function Assert-AuthorizedAuthenticodeSignature {
    param(
        [Parameter(Mandatory = $true)]
        [object]$Signature,
        [Parameter(Mandatory = $true)]
        [string]$AuthorizedThumbprint
    )

    if ("$($Signature.Status)" -ne "Valid") {
        throw "Authenticode verification failed: $($Signature.Status)"
    }
    if (
        $null -eq $Signature.SignerCertificate -or
        $Signature.SignerCertificate.Thumbprint.ToUpperInvariant() -ne $AuthorizedThumbprint
    ) {
        throw "signed binary signer differs from the authorized release identity"
    }
}

function Copy-StagedProgram {
    # File.Copy keeps the time of the source, and every file in an npm package is dated 1985. The
    # cleanup of installed Hive versions (0.17.0-test.15 to test.37) takes such a staged program
    # for an abandoned one and deletes it before it is published (OV170-393). A file written here
    # is dated now from its first byte on.
    param([Parameter(Mandatory = $true)][string]$Source,[Parameter(Mandatory = $true)][string]$Destination)
    $reader = [IO.File]::Open($Source,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
    try {
        $writer = [IO.File]::Open($Destination,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        try { $reader.CopyTo($writer); $writer.Flush($true) } finally { $writer.Dispose() }
    } finally { $reader.Dispose() }
}

function Publish-DirectInstall {
    param([string]$Binary,[string]$Prefix,[string]$Version,[string]$PackageVersion,[switch]$DeferLockedBackup)
    $stagedBinary=$null; $stagedReceipt=$null; $receiptStream=$null
    try {
        $binDirectory = [IO.Path]::Combine($Prefix, 'bin')
        $shareDirectory = [IO.Path]::Combine($Prefix, 'share\aigent-hive')
        Assert-SafeDirectoryChain -Path $Prefix
        Assert-SafeDirectoryChain -Path $binDirectory
        Assert-SafeDirectoryChain -Path $shareDirectory
        $destination = [IO.Path]::Combine($binDirectory, 'hive.exe')
        $receiptPath = [IO.Path]::Combine($shareDirectory, 'install-receipt.json')
        $pendingReceiptPath = [IO.Path]::Combine($shareDirectory, 'install-receipt.pending.json')
        Move-PendingReplacementRecord -SharePath $shareDirectory
        Repair-PendingDirectInstall -Destination $destination -ReceiptPath $receiptPath -PendingReceiptPath $pendingReceiptPath
        Assert-ExistingDirectInstall -Destination $destination -ReceiptPath $receiptPath
        $stagedBinary = [IO.Path]::Combine($binDirectory, ('.hive-install-' + [Guid]::NewGuid()))
        $stagedReceipt = [IO.Path]::Combine($shareDirectory, ('.install-receipt-' + [Guid]::NewGuid()))
        Assert-SafeDirectoryChain -Path $binDirectory
        Assert-SafeDirectoryChain -Path $shareDirectory
        Copy-StagedProgram -Source $Binary -Destination $stagedBinary
        $binaryDigest = Get-FileSha256 -Path $Binary
        $receiptJson = @{
            schema_version = 1
            owner = "direct"
            product = "aigent-hive"
            version = $Version
            package_version = $PackageVersion
            artifact_sha256 = "sha256:$binaryDigest"
        } | ConvertTo-Json -Compress
        $receiptBytes = [Text.UTF8Encoding]::new($false).GetBytes($receiptJson)
        $receiptStream = [IO.File]::Open($stagedReceipt,[IO.FileMode]::CreateNew,[IO.FileAccess]::ReadWrite,
            ([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
        $receiptStream.Lock(0, 1)
        $receiptStream.Write($receiptBytes, 0, $receiptBytes.Length)
        $receiptStream.Flush($true)
        Assert-SafeDirectoryChain -Path $binDirectory
        Assert-SafeDirectoryChain -Path $shareDirectory
        if ($null -ne (Get-Item -LiteralPath $pendingReceiptPath -Force -ErrorAction SilentlyContinue)) {
            throw 'existing hive install transaction is not recoverable'
        }
        Move-InstallFile -Source $stagedReceipt -Destination $pendingReceiptPath -Replace $false
        $stagedReceipt = $null
        Assert-SafeDirectoryChain -Path $binDirectory
        Assert-SafeDirectoryChain -Path $shareDirectory
        $deferredPackage = if ($DeferLockedBackup) { $PackageVersion } else { '' }
        $deferredIdentity = ''
        if ($DeferLockedBackup) {
            $scopeOutput = & $Binary __direct-install-scope --prefix $Prefix
            if ($LASTEXITCODE -ne 0) { throw 'cannot bind the direct replacement prefix' }
            $deferredIdentity = ($scopeOutput | ConvertFrom-Json).prefix_identity
        }
        Move-InstallFile -Source $stagedBinary -Destination $destination -Replace $true `
            -DeferredPackageVersion $deferredPackage -DeferredPrefixIdentity $deferredIdentity
        $stagedBinary = $null
        Assert-SafeDirectoryChain -Path $binDirectory
        Assert-SafeDirectoryChain -Path $shareDirectory
        # Keep the pending receipt locked until publication and removal finish.
        # ReplaceFile cannot consume that locked stream, so publish the same bytes from a closed copy.
        $stagedReceipt = [IO.Path]::Combine($shareDirectory, ('.install-receipt-final-' + [Guid]::NewGuid()))
        $finalStream=[IO.File]::Open($stagedReceipt,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        try { $finalStream.Write($receiptBytes,0,$receiptBytes.Length);$finalStream.Flush($true) } finally { $finalStream.Dispose() }
        Move-InstallFile -Source $stagedReceipt -Destination $receiptPath -Replace $true
        $stagedReceipt = $null
        [IO.File]::Delete($pendingReceiptPath)
        Write-Output "installed hive $Version to $binDirectory\hive.exe"
    } finally {
        if ($null -ne $receiptStream) { $receiptStream.Dispose() }
        foreach ($stagedPath in @($stagedBinary, $stagedReceipt)) {
            if ($null -ne $stagedPath -and (Test-Path -LiteralPath $stagedPath)) {
                Remove-Item -LiteralPath $stagedPath -Force
            }
        }
    }
}

$npmPackage = "win32-x64"
$archive = "$npmPackage-$PackageVersion.tgz"
$base = "https://registry.npmjs.org/@aigent-hive/$npmPackage/-"
$work = [IO.Path]::Combine([IO.Path]::GetTempPath(), ("aigent-hive-install-" + [Guid]::NewGuid()))
New-Item -ItemType Directory -Path $work | Out-Null
try {
    $archivePath = [IO.Path]::Combine($work, $archive)
    Invoke-WebRequest -UseBasicParsing -Uri "$base/$archive" -OutFile $archivePath
    $actual = Get-FileSha256 -Path $archivePath
    if ($ExpectedArchiveSha256 -ne $actual) {
        throw "release archive SHA-256 verification failed"
    }
    # The first tar.exe on PATH can be the one of Git, which reads "C:" as a remote host.
    $tar = [IO.Path]::Combine([Environment]::SystemDirectory, "tar.exe")
    if (-not [IO.File]::Exists($tar)) {
        $tarCommand = Get-Command tar.exe -ErrorAction SilentlyContinue
        if ($null -eq $tarCommand) {
            throw "Windows tar.exe is required to install the npm package"
        }
        $tar = $tarCommand.Source
    }
    $entries = @(& $tar -tzf $archivePath)
    if ($LASTEXITCODE -ne 0) {
        throw "release archive could not be listed"
    }
    $expectedEntries = @(
        "package/LICENSE",
        "package/README.md",
        "package/bin/hive.exe",
        "package/package.json"
    )
    if (
        $entries.Count -ne $expectedEntries.Count -or
        (Compare-Object `
            -ReferenceObject ($expectedEntries | Sort-Object) `
            -DifferenceObject ($entries | Sort-Object))
    ) {
        throw "release archive contains an unexpected path"
    }
    $verboseEntries = @(& $tar -tvzf $archivePath)
    if (
        $LASTEXITCODE -ne 0 -or
        ($verboseEntries | Where-Object { -not $_.StartsWith("-") })
    ) {
        throw "release archive contains an unsafe or nonregular entry"
    }
    & $tar -xzf $archivePath -C $work `
        "package/bin/hive.exe" "package/LICENSE"
    if ($LASTEXITCODE -ne 0) {
        throw "release archive could not be extracted"
    }
    $binary = [IO.Path]::Combine($work, "package\bin\hive.exe")
    if ($AuthorizedSignerThumbprint -ne "") {
        $signature = Get-AuthenticodeSignature -LiteralPath $binary
        Assert-AuthorizedAuthenticodeSignature `
            -Signature $signature `
            -AuthorizedThumbprint $AuthorizedSignerThumbprint
    }
    if (-not (Test-HiveBinaryVersion `
        -Path $binary `
        -ExpectedVersion $Version `
        -ExpectedPackageVersion $PackageVersion
    )) {
        throw "signed binary version differs from requested release"
    }

    Publish-DirectInstall -Binary $binary -Prefix $Prefix -Version $Version `
        -PackageVersion $PackageVersion -DeferLockedBackup:$DeferLockedBackup
}
finally {
    if (Test-Path -LiteralPath $work) {
        Remove-Item -LiteralPath $work -Recurse -Force
    }
}
