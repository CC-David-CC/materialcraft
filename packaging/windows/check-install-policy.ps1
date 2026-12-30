<#
.SYNOPSIS
  Check the compiled installation policy without installing any product.
.DESCRIPTION
  Uses Windows Installer's safe session (OpenPackage option 1). Only property-setting custom
  actions are exercised. No AppSearch, install, repair, removal or file-writing action runs.
#>
param([Parameter(Mandatory = $true)] [string] $MsiPath)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$policy = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'install-policy.json') | ConvertFrom-Json

function Read-Rows($Database, [string] $Sql, [int] $Columns) {
  $view = $Database.OpenView($Sql)

  try {
    [void]$view.Execute()
    while ($null -ne ($record = $view.Fetch())) {
      try {
        $values = @(for ($i = 1; $i -le $Columns; $i++) {
          $record.GetType().InvokeMember('StringData', 'GetProperty', $null, $record, @($i))
        })
        ,$values
      } finally {
        [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($record)
      }
    }
  } finally {
    try {
      [void]$view.Close()
    } finally {
      [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($view)
    }
  }
}

function Set-SessionProperty($Session, [string] $Name, [string] $Value) {
  [void]$Session.GetType().InvokeMember('Property', 'SetProperty', $null, $Session, @($Name, $Value))
}

function Get-SessionProperty($Session, [string] $Name) {
  $Session.GetType().InvokeMember('Property', 'GetProperty', $null, $Session, @($Name))
}

function Get-PackageTemplate($Database) {
  # Summary property 7 gives the architecture and language
  $summary = $Database.GetType().InvokeMember('SummaryInformation', 'GetProperty', $null, $Database, @(0))
  try {
    [string]$summary.GetType().InvokeMember('Property', 'GetProperty', $null, $summary, @(7))
  } finally {
    [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($summary)
  }
}

$installer = $null
$database = $null
$session = $null
try {
  $installer = New-Object -ComObject WindowsInstaller.Installer
  $file = (Resolve-Path -LiteralPath $MsiPath).Path
  $database = $installer.OpenDatabase($file, 0)
  $session = $installer.OpenPackage($file, 1)

  $properties = @{}
  foreach ($row in (Read-Rows $database 'SELECT `Property`, `Value` FROM `Property`' 2)) { $properties[$row[0]] = $row[1] }
  $secureProperties = @($properties['SecureCustomProperties'] -split ';')
  if ('INSTALLFOLDER' -notin $secureProperties) {
    throw 'The selected installation folder must survive elevation (secure INSTALLFOLDER).'
  }

  if ($properties['ALLUSERS'] -ne '2' -or $properties['MSIINSTALLPERUSER'] -ne '1' -or $properties['CRAFT_SCOPE'] -cne 'user') {
    throw 'Policy regression: new packages must default to the per-user dual-scope context.'
  }

  if ($properties['UpgradeCode'].Trim('{}') -ne $policy.upgradeCode) { throw 'The existing upgrade identity must not change.' }

  foreach ($property in @('CRAFT_SCOPE','CRAFT_USER_DIR','CRAFT_MACHINE_DIR')) {
    if ($property -notin $secureProperties) { throw "$property must survive elevation." }
  }

  # Keep the executable component identities from the published machine packages
  $template = Get-PackageTemplate $database
  if ($template -match '^(x64|Arm64)') {
    $components = @{}
    foreach ($row in (Read-Rows $database 'SELECT `Component`, `ComponentId` FROM `Component`' 2)) { $components[$row[0]] = $row[1] }
    if ($components['MaterialCraftApp'] -ne '{8B577EC5-2CD5-5CDE-9D8D-24FB1FABB2A7}' -or
        $components['MaterialCraftCli'] -ne '{16C48BE4-7183-5A92-853B-72A4C2DD92DE}') {
      throw 'The published machine-scope executable component identities must not change.'
    }
  }

  $directories = @{}
  foreach ($row in (Read-Rows $database 'SELECT `Directory`, `Directory_Parent`, `DefaultDir` FROM `Directory`' 3)) {
    $directories[$row[0]] = @($row[1], $row[2])
  }
  if ($directories['INSTALLFOLDER'][0] -ne 'CraftSuiteFolder' -or
      $directories['CraftSuiteFolder'][1] -ne 'ArtCraft') { throw 'Expected the app under the ArtCraft suite folder.' }

  $programs = $directories['CraftSuiteFolder'][0]
  if ($programs -eq 'ProgramFiles6432Folder') { $programs = $directories[$programs][0] }
  if ($programs -notin 'ProgramFilesFolder', 'ProgramFiles64Folder') {
    throw 'Use Windows Installer native folder redirection, not a hard-coded profile path.'
  }

  $guards = @(Read-Rows $database 'SELECT `Condition`, `Description` FROM `LaunchCondition`' 2 |
    Where-Object { $_[0] -match 'CRAFT_(USER|MACHINE)_DIR' })
  if ($guards.Count -ne 2) { throw 'Expected both duplicate-installation guards.' }

  $guardCases = 0
  foreach ($scope in @('', '2', '1')) {
    foreach ($user in @('', 'D:\Existing user app')) {
      foreach ($machine in @('', 'E:\Existing machine app')) {
        foreach ($installed in @('', '1')) {
          Set-SessionProperty $session 'ALLUSERS' $scope
          Set-SessionProperty $session 'Installed' $installed
          Set-SessionProperty $session 'CRAFT_USER_DIR' $user
          Set-SessionProperty $session 'CRAFT_MACHINE_DIR' $machine

          $allowed = $true
          foreach ($guard in $guards) {
            $value = $session.EvaluateCondition($guard[0])
            if ($value -notin 0, 1) { throw 'Invalid duplicate guard.' }
            if ($value -eq 0) { $allowed = $false }
          }

          $opposite = if ($scope -eq '1') { $user } else { $machine }
          $expected = [bool]$installed -or -not [bool]$opposite
          if ($allowed -ne $expected) { throw "Scope regression: ALLUSERS='$scope', user=$([bool]$user), machine=$([bool]$machine), maintenance=$([bool]$installed)." }
          $guardCases++
        }
      }
    }
  }

  # Replay only type 51 actions because they set properties without running an installer command
  $setPropertyActionType = 51
  $invalidActions = @(Read-Rows $database 'SELECT `Action`, `Type` FROM `CustomAction`' 2 |
    Where-Object { $_[0] -like 'Craft*' -and [int]$_[1] -ne $setPropertyActionType })
  if ($invalidActions.Count) {
    throw "Expected property-setting actions for installer policy replay: $($invalidActions[0][0])."
  }

  foreach ($scope in @('', '2', '1')) {
    foreach ($explicit in @('', 'F:\Chosen exact app')) {
      Set-SessionProperty $session 'ALLUSERS' $scope
      Set-SessionProperty $session 'INSTALLFOLDER' $explicit
      Set-SessionProperty $session 'CRAFT_USER_DIR' 'D:\Existing user app'
      Set-SessionProperty $session 'CRAFT_MACHINE_DIR' 'E:\Existing machine app'
      $action = if ($scope -eq '1') { 'CraftRestoreMachineFolder' } else { 'CraftRestoreUserFolder' }

      # Respect the authored guard before executing the compiled action
      $restore = @(Read-Rows $database ('SELECT `Condition` FROM `InstallExecuteSequence` WHERE `Action` = ''{0}''' -f $action) 1)[0]
      $selected = $session.EvaluateCondition($restore[0]) -eq 1
      if ($selected -eq [bool]$explicit) { throw "$action must run only when no folder was supplied (condition: $($restore[0]))." }
      if ($selected -and $session.DoAction($action) -ne 1) { throw 'Remembered-folder property action failed.' }

      $expected = if ($explicit) { $explicit } elseif ($scope -eq '1') { 'E:\Existing machine app' } else { 'D:\Existing user app' }
      if ((Get-SessionProperty $session 'INSTALLFOLDER') -ne $expected) { throw 'Custom or remembered folder was not preserved.' }
    }
  }

  $ui = @{}
  foreach ($row in (Read-Rows $database 'SELECT `Action`, `Sequence` FROM `InstallUISequence`' 2)) { $ui[$row[0]] = [int]$row[1] }
  if (-not ($ui['AppSearch'] -lt $ui['CraftPreferMachineScope'] -and
      $ui['CraftPreferMachineScope'] -lt $ui['CraftScopeDlg'] -and
      $ui['CraftScopeDlg'] -lt $ui['FindRelatedProducts'] -and
      $ui['FindRelatedProducts'] -lt $ui['LaunchConditions'] -and
      $ui['CraftScopeDlg'] -lt $ui['CraftRestoreUserFolder'] -and $ui['CraftRestoreUserFolder'] -lt $ui['CostInitialize'] -and
      $ui['CraftScopeDlg'] -lt $ui['CraftRestoreMachineFolder'] -and $ui['CraftRestoreMachineFolder'] -lt $ui['CostInitialize'])) {
    throw 'Scope must be chosen after AppSearch and before FindRelatedProducts, launch checks and costing.'
  }

  # Full UI needs its own defaults because Windows Installer resolves Program Files before scope selection
  $defaults = @(Read-Rows $database 'SELECT `Action`, `Sequence`, `Condition` FROM `InstallUISequence`' 3 | Where-Object { $_[0] -like 'CraftDefault*' })
  if ($defaults.Count -lt 2) { throw 'The wizard must set the new-install folder after the scope page; Program Files is resolved before the choice.' }
  foreach ($row in $defaults) {
    if (-not ($ui['CraftScopeDlg'] -lt [int]$row[1] -and [int]$row[1] -lt $ui['CostInitialize'])) { throw "$($row[0]) must run after the scope page and before costing." }
  }
  if (@(Read-Rows $database 'SELECT `Action` FROM `InstallExecuteSequence`' 1 | Where-Object { $_[0] -like 'CraftDefault*' }).Count) {
    throw 'Silent installs must not use the wizard-only default folder actions.'
  }

  # An x86 package uses the 32-bit Program Files root on 64-bit Windows
  $machineRoot = if ($template -match '^Intel') {
    if (Get-SessionProperty $session 'VersionNT64') { ${env:ProgramFiles(x86)} } else { $env:ProgramFiles }
  } elseif ($env:ProgramW6432) { $env:ProgramW6432 } else { $env:ProgramFiles }
  $machineFolder = (Join-Path $machineRoot "ArtCraft\$($policy.name)") + '\'

  foreach ($scope in @('1', '')) {
    Set-SessionProperty $session 'ALLUSERS' $scope
    Set-SessionProperty $session 'INSTALLFOLDER' ''
    Set-SessionProperty $session 'CRAFT_MACHINE_DIR' ''
    Set-SessionProperty $session 'CRAFT_USER_DIR' ''

    foreach ($row in @($defaults | Sort-Object { [int]$_[1] })) {
      if ($session.EvaluateCondition($row[2]) -eq 1 -and $session.DoAction($row[0]) -ne 1) { throw "$($row[0]) failed." }
    }

    $folder = Get-SessionProperty $session 'INSTALLFOLDER'
    $wanted = if ($scope -eq '1') { $machineFolder } else { (Join-Path $env:LOCALAPPDATA "Programs\ArtCraft\$($policy.name)") + '\' }
    if ($folder -ine $wanted) { throw "Wizard default folder for ALLUSERS='$scope' is '$folder', expected '$wanted'." }
  }

  # Replay full UI in order because remembered folders must take precedence over defaults
  $uiFolderActions = @(Read-Rows $database 'SELECT `Action`, `Sequence`, `Condition` FROM `InstallUISequence`' 3 |
    Where-Object { $_[0] -match '^Craft(Restore|Default)' } | Sort-Object { [int]$_[1] })
  $userDefault = (Join-Path $env:LOCALAPPDATA "Programs\ArtCraft\$($policy.name)") + '\'

  foreach ($case in @(
      @('1', 'D:\Remembered user app', 'E:\Remembered machine app', '', 'E:\Remembered machine app'),
      @('', 'D:\Remembered user app', 'E:\Remembered machine app', '', 'D:\Remembered user app'),
      @('1', '', '', '', $machineFolder),
      @('', '', '', '', $userDefault),
      @('1', 'D:\Remembered user app', 'E:\Remembered machine app', 'F:\Chosen exact app', 'F:\Chosen exact app'))) {
    Set-SessionProperty $session 'Installed' ''
    Set-SessionProperty $session 'ALLUSERS' $case[0]
    Set-SessionProperty $session 'CRAFT_USER_DIR' $case[1]
    Set-SessionProperty $session 'CRAFT_MACHINE_DIR' $case[2]
    Set-SessionProperty $session 'INSTALLFOLDER' $case[3]

    foreach ($row in $uiFolderActions) {
      if ($session.EvaluateCondition($row[2]) -eq 1 -and $session.DoAction($row[0]) -ne 1) { throw "$($row[0]) failed." }
    }

    $folder = Get-SessionProperty $session 'INSTALLFOLDER'
    if ($folder -ine $case[4]) { throw "Full-UI folder for ALLUSERS='$($case[0])' is '$folder', expected '$($case[4])'." }
  }

  $execute = @{}
  foreach ($row in (Read-Rows $database 'SELECT `Action`, `Sequence` FROM `InstallExecuteSequence`' 2)) { $execute[$row[0]] = [int]$row[1] }

  foreach ($action in @('CraftRestoreUserFolder','CraftRestoreMachineFolder')) {
    if (-not ($execute['AppSearch'] -lt $execute[$action] -and $execute[$action] -lt $execute['CostInitialize'])) {
      throw 'Silent updates must restore the folder before directory costing.'
    }
  }

  foreach ($resolver in @('CraftUFromLegacyExe','CraftMFromLegacyExe')) {
    if (-not ($execute['AppSearch'] -lt $execute[$resolver] -and $execute[$resolver] -lt $execute['LaunchConditions'])) {
      throw 'Both legacy folder resolvers must run after AppSearch and before the launch checks.'
    }
  }

  # Inspect compiled locators and inject search results so the replay never performs AppSearch
  $appSearch = @{}
  foreach ($row in (Read-Rows $database 'SELECT `Property`, `Signature_` FROM `AppSearch`' 2)) { $appSearch[$row[0]] = $row[1] }
  $locators = @{}
  foreach ($row in (Read-Rows $database 'SELECT `Signature_`, `Root`, `Key`, `Name`, `Type` FROM `RegLocator`' 5)) { $locators[$row[0]] = $row }
  $appPaths = "^Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\\$([regex]::Escape($policy.id))\.exe$"

  # Compare locator type independently of the flag that selects the registry view
  $searchContract = @(
    @('DIR',       'exact', "Software\$($policy.name)", 'InstallDir',    '2'),
    @('FOLDER',    'exact', "Software\$($policy.name)", 'InstallFolder', '2'),
    @('PATH',      'regex', $appPaths,                  'Path',          '2'),
    @('EXEFOLDER', 'regex', $appPaths,                  '',              '1'),
    @('EXE',       'regex', $appPaths,                  '',              '1'))

  $resolverCases = @(
    @{ name = 'every record, DIR wins';        dir = 'D:\Dir\'; folder = 'D:\Folder\'; path = 'D:\Path\'; exeFolder = 'D:\Exe\'; exe = 'D:\Exe\app.exe'; existing = '';            expected = 'D:\Dir\' },
    @{ name = 'FOLDER wins without DIR';       dir = '';        folder = 'D:\Folder\'; path = 'D:\Path\'; exeFolder = 'D:\Exe\'; exe = 'D:\Exe\app.exe'; existing = '';            expected = 'D:\Folder\' },
    @{ name = 'PATH wins without DIR, FOLDER'; dir = '';        folder = '';           path = 'D:\Path\'; exeFolder = 'D:\Exe\'; exe = 'D:\Exe\app.exe'; existing = '';            expected = 'D:\Path\' },
    @{ name = 'legacy exe folder is last';     dir = '';        folder = '';           path = '';         exeFolder = 'D:\Exe\'; exe = 'D:\Exe\app.exe'; existing = '';            expected = 'D:\Exe\' },
    @{ name = 'legacy folder needs the exe';   dir = '';        folder = '';           path = '';         exeFolder = 'D:\Exe\'; exe = '';               existing = '';            expected = '' },
    @{ name = 'a preset folder is kept';       dir = 'D:\Dir\'; folder = 'D:\Folder\'; path = 'D:\Path\'; exeFolder = 'D:\Exe\'; exe = 'D:\Exe\app.exe'; existing = 'P:\Preset\'; expected = 'P:\Preset\' })

  foreach ($scopeSpec in @(@('U', '1', 'CRAFT_USER_DIR'), @('M', '2', 'CRAFT_MACHINE_DIR'))) {
    $scopeLetter = $scopeSpec[0]
    $folderProperty = $scopeSpec[2]

    foreach ($item in $searchContract) {
      $property = "CRAFT_${scopeLetter}_$($item[0])"
      $locator = if ($appSearch.ContainsKey($property)) { $locators[$appSearch[$property]] } else { $null }
      $matchesKey = $null -ne $locator -and $(if ($item[1] -eq 'exact') { $locator[2] -eq $item[2] } else { $locator[2] -match $item[2] })
      if (-not $matchesKey -or $locator[1] -ne $scopeSpec[1] -or $locator[3] -ne $item[3] -or ([int]$locator[4] -band 3) -ne [int]$item[4]) {
        throw "Compiled search for $property is missing or points at the wrong registry location."
      }
    }

    $chain = @(Read-Rows $database 'SELECT `Action`, `Sequence`, `Condition` FROM `InstallExecuteSequence`' 3 |
      Where-Object { $_[0] -match "^Craft${scopeLetter}From" } | Sort-Object { [int]$_[1] })
    $order = @($chain | ForEach-Object { $_[0] }) -join ','
    if ($order -ne "Craft${scopeLetter}FromDIR,Craft${scopeLetter}FromFOLDER,Craft${scopeLetter}FromPATH,Craft${scopeLetter}FromLegacyExe") {
      throw "Remembered-folder resolvers for scope $scopeLetter run in the wrong order: $order"
    }

    foreach ($case in $resolverCases) {
      Set-SessionProperty $session $folderProperty $case.existing
      Set-SessionProperty $session "CRAFT_${scopeLetter}_DIR" $case.dir
      Set-SessionProperty $session "CRAFT_${scopeLetter}_FOLDER" $case.folder
      Set-SessionProperty $session "CRAFT_${scopeLetter}_PATH" $case.path
      Set-SessionProperty $session "CRAFT_${scopeLetter}_EXEFOLDER" $case.exeFolder
      Set-SessionProperty $session "CRAFT_${scopeLetter}_EXE" $case.exe

      foreach ($row in $chain) {
        if ($session.EvaluateCondition($row[2]) -eq 1 -and $session.DoAction($row[0]) -ne 1) { throw "$($row[0]) failed." }
      }

      $resolvedFolder = Get-SessionProperty $session $folderProperty
      if ($resolvedFolder -ne $case.expected) { throw "Resolver chain for scope $scopeLetter, case '$($case.name)': got '$resolvedFolder', expected '$($case.expected)'." }
    }
  }

  $events = @(Read-Rows $database 'SELECT `Event`, `Argument`, `Condition`, `Ordering` FROM `ControlEvent` WHERE `Dialog_` = ''CraftScopeDlg'' AND `Control_` = ''Next'' ORDER BY `Ordering`' 4)

  # The preference action can override the initial radio selection before the dialog opens
  $preference = @(Read-Rows $database 'SELECT `Condition` FROM `InstallUISequence` WHERE `Action` = ''CraftPreferMachineScope''' 1)[0]

  foreach ($case in @(
      @{ allUsers = '2'; user = '';                machine = '';                expected = 'user' },
      @{ allUsers = '';  user = '';                machine = '';                expected = 'user' },
      @{ allUsers = '';  user = 'D:\Existing app'; machine = '';                expected = 'user' },
      @{ allUsers = '2'; user = 'D:\Existing app'; machine = 'E:\Existing app'; expected = 'user' },
      @{ allUsers = '1'; user = '';                machine = '';                expected = 'machine' },
      @{ allUsers = '2'; user = '';                machine = 'E:\Existing app'; expected = 'machine' })) {
    Set-SessionProperty $session 'ALLUSERS' $case.allUsers
    Set-SessionProperty $session 'CRAFT_SCOPE' $properties['CRAFT_SCOPE']
    Set-SessionProperty $session 'CRAFT_USER_DIR' $case.user
    Set-SessionProperty $session 'CRAFT_MACHINE_DIR' $case.machine

    $selected = $session.EvaluateCondition($preference[0])
    if ($selected -notin 0, 1) { throw 'Invalid scope preference condition.' }
    if ($selected -eq 1 -and $session.DoAction('CraftPreferMachineScope') -ne 1) { throw 'Scope preference action failed.' }

    if ((Get-SessionProperty $session 'CRAFT_SCOPE') -cne $case.expected) {
      throw "Full-UI scope must initially be '$($case.expected)' for ALLUSERS='$($case.allUsers)', user=$([bool]$case.user), machine=$([bool]$case.machine)."
    }
  }

  # Switching the scope must reset both context properties
  foreach ($choice in @('machine','user','machine','user')) {
    Set-SessionProperty $session 'CRAFT_SCOPE' $choice

    foreach ($event in $events) {
      if ($event[0] -notmatch '^\[([^\]]+)\]$') { continue }
      $property = $Matches[1]
      if ($session.EvaluateCondition($event[2]) -eq 1) {
        Set-SessionProperty $session $property $(if ($event[1] -eq '{}') { '' } else { $event[1] })
      }
    }

    $allUsers = Get-SessionProperty $session 'ALLUSERS'
    $perUser = Get-SessionProperty $session 'MSIINSTALLPERUSER'
    if (($choice -eq 'machine' -and ($allUsers -ne '1' -or $perUser)) -or
        ($choice -eq 'user' -and ($allUsers -or $perUser -ne '1'))) {
      throw 'Scope selector does not reset the requested installation context.'
    }
  }

  Set-SessionProperty $session 'Installed' ''

  foreach ($route in @(@('WelcomeDlg', 'Next', 'InstallDirDlg'), @('InstallDirDlg', 'Back', 'WelcomeDlg'))) {
    $dialog = $route[0]
    $control = $route[1]
    $routes = @(Read-Rows $database "SELECT ``Argument``, ``Condition`` FROM ``ControlEvent`` WHERE ``Dialog_`` = '$dialog' AND ``Control_`` = '$control' AND ``Event`` = 'NewDialog' ORDER BY ``Ordering``" 2)

    $destination = ''
    foreach ($event in $routes) {
      if ($session.EvaluateCondition($event[1]) -eq 1) { $destination = $event[0] }
    }

    if ($destination -ne $route[2]) { throw 'Skipping the licence page must work in both navigation directions.' }
  }

  $registry = @(Read-Rows $database 'SELECT `Root`, `Key`, `Name`, `Value` FROM `Registry`' 4)
  if (@($registry | Where-Object { $_[0] -in '1', '2' }).Count) { throw 'Registration must follow the selected context, not force HKCU or HKLM.' }
  if (@($registry | Where-Object { $_[0] -eq '0' -and $_[1] -match '^Software\\Classes(\\|$)' }).Count) {
    throw 'HKCR keys must be relative to Classes.'
  }

  foreach ($entry in $policy.registry) {
    $found = @($registry | Where-Object { $_[0] -eq $entry[0] -and $_[1] -eq $entry[1] -and $_[2] -eq $entry[2] -and $_[3] -eq $entry[3] })
    if ($found.Count -ne 1) { throw "Lost or changed registration: $($entry[1]) / $($entry[2])" }
  }

  $installDir = @($registry | Where-Object { $_[0] -eq '-1' -and $_[1] -eq "Software\$($policy.name)" -and $_[2] -eq 'InstallDir' -and $_[3] -eq '[INSTALLFOLDER]' })
  if ($installDir.Count -ne 1) { throw 'A context-sensitive installation-folder record is required.' }

  Write-Output "PASS $($policy.name): $guardCases scope cases, folder preservation, action sequencing and registry contract. No installation performed."
} finally {
  foreach ($comObject in @($session, $database, $installer)) {
    if ($null -ne $comObject) { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($comObject) }
  }
}
