param(
    [ValidateSet('folio')]
    [string[]] $App = @('folio'),
    [switch] $Editor,
    [switch] $Structure
)
$ErrorActionPreference = 'Stop'
if ($Editor -and $Structure) { throw 'Choose either -Editor or -Structure' }
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes

function Wait-For($Description, [scriptblock] $Query) {
    for ($i = 0; $i -lt 80; $i++) {
        $result = & $Query
        if ($null -ne $result) { return $result }
        Start-Sleep -Milliseconds 100
    }
    throw "Timed out waiting for $Description"
}

function Find-Id($Root, $Id) {
    $condition = [Windows.Automation.PropertyCondition]::new(
        [Windows.Automation.AutomationElement]::AutomationIdProperty, $Id)
    Wait-For $Id { $Root.FindFirst([Windows.Automation.TreeScope]::Descendants, $condition) }
}

function Find-Name($Root, $Name, $Type) {
    $conditions = [Windows.Automation.Condition[]] @(
        [Windows.Automation.PropertyCondition]::new(
            [Windows.Automation.AutomationElement]::NameProperty, $Name),
        [Windows.Automation.PropertyCondition]::new(
            [Windows.Automation.AutomationElement]::ControlTypeProperty, $Type)
    )
    $condition = [Windows.Automation.AndCondition]::new($conditions)
    Wait-For $Name { $Root.FindFirst([Windows.Automation.TreeScope]::Descendants, $condition) }
}

function Check-Editor($Window, $Source) {
    foreach ($mode in @('Plain Text', 'Rich Text')) {
        $modeButton = Find-Name $Window $mode ([Windows.Automation.ControlType]::Button)
        $modeButton.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
        $surface = Find-Name $Window "$mode editor" ([Windows.Automation.ControlType]::Edit)
        if ($surface.Current.AutomationId -ne 'folio-editor') { throw 'Unexpected editor ID' }
        $text = $surface.GetCurrentPattern([Windows.Automation.TextPattern]::Pattern)
        $value = $surface.GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
        $expected = $Source
        if ($mode -eq 'Rich Text') {
            $expected = $expected.Replace('# Agreement', 'Agreement').Replace('**now**', 'now')
        }
        $original = $text.DocumentRange.GetText(-1)
        if ($original -cne $expected -or $value.Current.IsReadOnly) { throw 'Unexpected editable document text' }
        $target = $text.DocumentRange.FindText('Final target.', $false, $false)
        if ($null -eq $target) { throw 'Missing offscreen text' }
        $target.ScrollIntoView($true)
        [void] (Wait-For 'offscreen range bounds' {
            if ($target.GetBoundingRectangles().Length -gt 0) { $true }
        })
        $target.Select()
        [void] (Wait-For 'offscreen text selection' {
            if ($text.GetSelection()[0].GetText(-1) -ceq 'Final target.') { $true }
        })
        $word = $text.DocumentRange.FindText('now', $false, $false)
        $word.Select()
        [void] (Wait-For 'word selection' {
            if ($text.GetSelection()[0].GetText(-1) -ceq 'now') { $true }
        })
        $changed = $original.Replace('now', 'soon')
        $value.SetValue($changed)
        [void] (Wait-For 'ValuePattern replacement' {
            if ($text.DocumentRange.GetText(-1) -ceq $changed) { $true }
        })
        $text.DocumentRange.FindText('soon', $false, $false).Select()
        [void] (Wait-For 'replacement word selection' {
            if ($text.GetSelection()[0].GetText(-1) -ceq 'soon') { $true }
        })
        $value.SetValue($original)
        [void] (Wait-For 'ValuePattern restore' {
            if ($text.DocumentRange.GetText(-1) -ceq $original) { $true }
        })
        "folio ${mode}: TextPattern document, offscreen range and Selection; ValuePattern edit and restore verified"
    }
}

function Check-Structure($Window, $Heading, $Party, $Due) {
    $missing = $false
    foreach ($mode in @('Plain Text', 'Rich Text')) {
        $button = Find-Name $Window $mode ([Windows.Automation.ControlType]::Button)
        $button.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
        $surface = Find-Name $Window "$mode editor" ([Windows.Automation.ControlType]::Edit)
        $headingNode = Find-Name $surface $Heading ([Windows.Automation.ControlType]::Text)
        $headingLevel = [Windows.Automation.AutomationProperty]::LookupById(30173)
        $level = if ($headingLevel) { $headingNode.GetCurrentPropertyValue($headingLevel, $true) }
        $tableCondition = [Windows.Automation.PropertyCondition]::new(
            [Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Table)
        $table = Wait-For 'document table' {
            $surface.FindFirst([Windows.Automation.TreeScope]::Descendants, $tableCondition)
        }
        $cell = Find-Name $table 'Amount' ([Windows.Automation.ControlType]::DataItem)
        $grid = $null
        $tablePattern = $null
        $item = $null
        $hasGrid = $table.TryGetCurrentPattern([Windows.Automation.GridPattern]::Pattern, [ref] $grid)
        $hasTable = $table.TryGetCurrentPattern([Windows.Automation.TablePattern]::Pattern, [ref] $tablePattern)
        $hasHeaders = $cell.TryGetCurrentPattern([Windows.Automation.TableItemPattern]::Pattern, [ref] $item)
        $headers = if ($hasHeaders) { @($item.Current.GetColumnHeaderItems() | ForEach-Object { $_.Current.Name }) }
        $text = $surface.GetCurrentPattern([Windows.Automation.TextPattern]::Pattern)
        $range = $text.DocumentRange.GetText(-1)
        if ($range.IndexOf($Party) -lt 0 -or $range.IndexOf($Party) -ge $range.IndexOf($Due)) { throw 'Table text order' }
        $headingRange = $text.DocumentRange.FindText($Heading, $false, $false)
        if ($null -eq $headingRange -or $headingRange.GetBoundingRectangles().Length -lt 2) { throw 'Missing wrapped heading bounds' }
        [void] (Find-Name $surface 'Details' ([Windows.Automation.ControlType]::Hyperlink))
        [void] (Find-Name $surface 'Field buyer' ([Windows.Automation.ControlType]::Button))
        "folio ${mode}: HeadingLevel=$level GridPattern=$hasGrid TablePattern=$hasTable TableItemPattern=$hasHeaders column headers=$headers; wrapped heading, document range, link and field checked"
        if ($hasGrid -and ($grid.Current.RowCount -ne 3 -or $grid.Current.ColumnCount -ne 2)) { throw 'Grid dimensions' }
        if ($hasTable -and $tablePattern.Current.GetColumnHeaders().Length -ne 2) { throw 'Table column headers' }
        if ($hasHeaders -and $Due -cnotin $headers) { throw 'Missing later-row column header' }
        if ($level -ne 80053 -or !$hasGrid -or !$hasTable -or !$hasHeaders) { $missing = $true }
    }
    if ($missing) { throw 'The Windows provider is missing native heading level or table patterns' }
}

$worktree = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$build = Join-Path $worktree 'target\debug'
if ($Editor -or $Structure) { $App = @('folio') }
foreach ($name in $App) {
    $expected = Join-Path $build "$name.exe"
    $binary = Get-Item -LiteralPath $expected
    if ($binary.LinkType -or $binary.FullName -ne $expected) {
        throw "Expected a regular worktree binary at $expected"
    }
    $profile = Join-Path ([IO.Path]::GetTempPath()) "shell-ax-$([guid]::NewGuid())"
    [void] (New-Item -ItemType Directory -Path $profile)
    $process = $null
    try {
        $start = [Diagnostics.ProcessStartInfo]::new($binary.FullName)
        $start.UseShellExecute = $false
        $start.WorkingDirectory = $profile
        $start.EnvironmentVariables['SHELL_AX_PROFILE'] = $profile
        foreach ($key in @($start.EnvironmentVariables.Keys)) {
            if ($key -like 'FOLIO_*' -or $key -like 'PDF_*' -or ($key -like 'SHELL_AX_*' -and $key -ne 'SHELL_AX_PROFILE')) {
                $start.EnvironmentVariables.Remove($key)
            }
        }
        if ($Editor -or $Structure) {
            if ($Structure) {
                $heading = "Rules $([char]::ConvertFromUtf32(0x1F389)) " + ("Another heading word. " * 22).TrimEnd()
                $party = "Party $([char]::ConvertFromUtf32(0x1F389))"
                $due = "Due e$([char] 0x301)"
                $source = "### $heading`n`n|= $party | Start |`n| Customer | Amount |`n| Payment |= $due |`n`n[Details](https://example.test/) {{buyer}}`n"
            } else {
                $source = "# Agreement`n`nPay **now**.`n" + ("Filler line.`n" * 100) + "Final target.`n"
            }
            $file = Join-Path $profile 'Editor.folio'
            $fixture = Join-Path $profile 'fixture'
            [void] (New-Item -ItemType Directory -Path $fixture)
            $utf8 = [Text.UTF8Encoding]::new($false)
            $id = [guid]::NewGuid().ToString('N')
            $info = @{ 'com.synckhub.folio' = @{
                version = 1
                parts = @(@{ id = $id; file = 'text.fdoc'; name = 'Editor' })
            } } | ConvertTo-Json -Depth 4
            [IO.File]::WriteAllText((Join-Path $fixture 'info.json'), $info, $utf8)
            [IO.File]::WriteAllText((Join-Path $fixture 'settings.json'), '{}', $utf8)
            [IO.File]::WriteAllText((Join-Path $fixture 'text.fdoc'), $source.Replace("`nPay", "`r`nPay"), $utf8)
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            [IO.Compression.ZipFile]::CreateFromDirectory($fixture, $file)
            $start.Arguments = '"' + $file + '"'
        } else {
            $start.EnvironmentVariables['SHELL_AX_SMOKE'] = '1'
        }
        $process = [Diagnostics.Process]::Start($start)
        if ($process.MainModule.FileName -ne $expected) {
            throw 'Unexpected executable for the child PID'
        }
        $condition = [Windows.Automation.PropertyCondition]::new(
            [Windows.Automation.AutomationElement]::ProcessIdProperty, $process.Id)
        $window = Wait-For "$name UIA window" {
            [Windows.Automation.AutomationElement]::RootElement.FindFirst(
                [Windows.Automation.TreeScope]::Children, $condition)
        }
        if ($Structure) {
            Check-Structure $window $heading $party $due
            continue
        }
        if ($Editor) {
            Check-Editor $window $source
            continue
        }
        $press = Find-Id $window 'ax-press'
        $disabled = Find-Id $window 'ax-disabled'
        $input = Find-Id $window 'ax-input'
        foreach ($element in @($press, $disabled, $input)) {
            '{0}: id={1} name={2} type={3} enabled={4} patterns={5}' -f $name,
                $element.Current.AutomationId, $element.Current.Name, $element.Current.ControlType.ProgrammaticName,
                $element.Current.IsEnabled, (($element.GetSupportedPatterns() | ForEach-Object ProgrammaticName) -join ',')
        }
        if ($disabled.Current.IsEnabled -or !$press.Current.IsEnabled) {
            throw 'Unexpected button enablement'
        }
        $invoke = $press.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern)
        $invoke.Invoke()
        $received = [Windows.Automation.PropertyCondition]::new(
            [Windows.Automation.AutomationElement]::NameProperty, 'Fixture action received')
        [void] (Wait-For 'action receipt' {
            $window.FindFirst([Windows.Automation.TreeScope]::Descendants, $received)
        })
        $tree = Wait-For 'AccessKit tree' {
            $path = Join-Path $profile 'accesskit.json'
            if (Test-Path -LiteralPath $path) {
                try { Get-Content -LiteralPath $path -Raw | ConvertFrom-Json } catch {}
            }
        }
        $nodes = @($tree.nodes.PSObject.Properties | ForEach-Object Value)
        $ids = @($nodes | ForEach-Object accesskit_id | Sort-Object -Unique)
        if ($ids.Count -ne $nodes.Count) { throw 'Duplicate AccessKit IDs' }
        foreach ($role in @('Tab', 'Heading', 'Table', 'Row', 'Cell')) {
            $count = @($nodes | Where-Object { $_.aria.role -eq $role }).Count
            "${name}: AccessKit role $role count=$count"
            if (!$count) { throw "Missing $role" }
        }
    } finally {
        if ($null -ne $process -and !$process.HasExited) { $process.Kill(); $process.WaitForExit() }
        Remove-Item -LiteralPath $profile -Recurse -Force
    }
}
