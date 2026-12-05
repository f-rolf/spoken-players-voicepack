; Complete offline installer. Generated config.iss and payload.iss are build inputs.
#include "config.iss"
#include "payload.iss"

[Setup]
AppId={{761B8789-B864-4C4E-98B1-5A0519A0DAA9}
AppName=Spoken Players
AppVersion={#Version}
AppPublisher=Spoken Players
SetupArchitecture=x64
DefaultDirName={autopf}\Spoken Players
DisableProgramGroupPage=yes
DisableWelcomePage=no
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
CloseApplications=no
OutputDir={#BuildOutput}
OutputBaseFilename=SpokenPlayersVoicepack-Setup
Compression=lzma2/fast
SolidCompression=yes
WizardStyle=modern
UninstallDisplayName=Spoken Players (engine and voices)
UninstallLogMode=overwrite
SetupLogging=yes

[Messages]
WelcomeLabel2=This installs Spoken Players, its speech engine and all 46 current character voices.%n%nEverything is included. No voice downloads or separate voice-pack installation are needed.%n%nClose World of Warcraft and Battle.net before continuing. The engine's code-signing certificate will be added to the Windows trusted certificate stores so WoW can load its voices.
FinishedLabel=Spoken Players and its voices are installed. Start World of Warcraft and type /sp.%n%nRestart WoW if it was open. The addon and your game settings are kept if you later uninstall the speech engine.

[Registry]
Root: HKLM; Subkey: "SOFTWARE\Classes\CLSID\{#EngineClsid}"; ValueType: string; ValueName: ""; ValueData: "Spoken Voice Engine"; Flags: uninsdeletekey
Root: HKLM; Subkey: "SOFTWARE\Classes\CLSID\{#EngineClsid}\InprocServer32"; ValueType: string; ValueName: ""; ValueData: "{app}\spoken_voice.dll"
Root: HKLM; Subkey: "SOFTWARE\Classes\CLSID\{#EngineClsid}\InprocServer32"; ValueType: string; ValueName: "ThreadingModel"; ValueData: "Both"
Root: HKLM; Subkey: "SOFTWARE\Spoken Players"; ValueType: string; ValueName: "Game"; ValueData: "{code:GameChoice}"; Flags: uninsdeletekey
Root: HKLM; Subkey: "SOFTWARE\Spoken Players"; ValueType: string; ValueName: "WoWDirectory"; ValueData: "{code:WoWDirectory}"

[Code]
var
  WoWPage: TInputDirWizardPage;
  PreviousCertificate: String;
  PreviousRootOwned, PreviousPublisherOwned: Boolean;
  RootAddedThisRun, PublisherAddedThisRun: Boolean;
  NewRootOwned, NewPublisherOwned: Boolean;

function CreateFileW(Name: String; Access, Share: Cardinal; Security: NativeInt;
  Disposition, Flags: Cardinal; Template: NativeInt): NativeInt;
  external 'CreateFileW@kernel32.dll stdcall';
function CloseHandle(Handle: NativeInt): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';

function IsWoWRoot(Directory: String): Boolean;
begin
  Result := DirExists(AddBackslash(Directory) + '_retail_') or
            DirExists(AddBackslash(Directory) + '_forever_') or
            DirExists(AddBackslash(Directory) + '_classic_') or
            DirExists(AddBackslash(Directory) + '_classic_era_');
end;

function NormalizeWoW(Directory: String): String;
var Name: String;
begin
  Result := RemoveBackslashUnlessRoot(Directory);
  Name := ExtractFileName(Result);
  if (Name = '_retail_') or (Name = '_forever_') or (Name = '_classic_') or (Name = '_classic_era_') then
    Result := ExtractFileDir(Result);
end;

function DetectWoW: String;
var Candidate: String;
begin
  Result := NormalizeWoW(ExpandConstant('{param:WOWDIR|}'));
  if Result <> '' then Exit;
  if RegQueryStringValue(HKLM64, 'SOFTWARE\Spoken Players', 'WoWDirectory', Candidate) then
    if IsWoWRoot(Candidate) then begin Result := Candidate; Exit; end;
  if RegQueryStringValue(HKLM32, 'SOFTWARE\Blizzard Entertainment\World of Warcraft', 'InstallPath', Candidate) then begin
    Candidate := NormalizeWoW(Candidate);
    if IsWoWRoot(Candidate) then begin Result := Candidate; Exit; end;
  end;
  if RegQueryStringValue(HKLM64, 'SOFTWARE\Blizzard Entertainment\World of Warcraft', 'InstallPath', Candidate) then begin
    Candidate := NormalizeWoW(Candidate);
    if IsWoWRoot(Candidate) then begin Result := Candidate; Exit; end;
  end;
  Candidate := ExpandConstant('{commonpf32}\World of Warcraft');
  if IsWoWRoot(Candidate) then begin Result := Candidate; Exit; end;
  Candidate := ExpandConstant('{commonpf64}\World of Warcraft');
  if IsWoWRoot(Candidate) then begin Result := Candidate; Exit; end;
end;

function ValidThumbprint(Thumbprint: String): Boolean;
var I: Integer;
begin
  Result := Length(Thumbprint) = 40;
  if not Result then Exit;
  for I := 1 to Length(Thumbprint) do
    if Pos(Uppercase(Thumbprint[I]), '0123456789ABCDEF') = 0 then begin Result := False; Exit; end;
end;

procedure ReadCertificateOwnership;
var Owned: Cardinal;
begin
  PreviousCertificate := '';
  PreviousRootOwned := False;
  PreviousPublisherOwned := False;
  if not RegQueryStringValue(HKLM64, 'SOFTWARE\Spoken Players', 'Certificate', PreviousCertificate) then Exit;
  if not ValidThumbprint(PreviousCertificate) then begin PreviousCertificate := ''; Exit; end;
  if RegQueryDWordValue(HKLM64, 'SOFTWARE\Spoken Players', 'OwnedRoot', Owned) then PreviousRootOwned := Owned = 1;
  if RegQueryDWordValue(HKLM64, 'SOFTWARE\Spoken Players', 'OwnedPublisher', Owned) then PreviousPublisherOwned := Owned = 1;
end;

procedure InitializeWizard;
begin
  { Capture ownership before any installation registry entries are rewritten. }
  ReadCertificateOwnership;
  WoWPage := CreateInputDirPage(wpSelectDir, 'World of Warcraft',
    'Where is World of Warcraft installed?',
    'Choose the World of Warcraft folder containing _retail_, _forever_ or your other game folders. The included addons will be installed there.', False, '');
  WoWPage.Add('World of Warcraft folder:');
  WoWPage.Values[0] := DetectWoW;
end;

function WoWDirectory(Param: String): String;
begin
  Result := NormalizeWoW(WoWPage.Values[0]);
end;

function GameChoice(Param: String): String;
begin
  Result := Lowercase(ExpandConstant('{param:game|}'));
  if Result = '' then RegQueryStringValue(HKLM64, 'SOFTWARE\Spoken Players', 'Game', Result);
  if (Result <> 'forever') and (Result <> 'retail') then Result := 'all';
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if CurPageID = WoWPage.ID then begin
    Result := IsWoWRoot(WoWDirectory(''));
    if not Result then MsgBox('Select the World of Warcraft folder containing a game folder such as _retail_ or _forever_.', mbError, MB_OK);
  end;
end;

function GameFlavor(Index: Integer): String;
begin
  case Index of
    0: Result := '_retail_';
    1: Result := '_forever_';
    2: Result := '_classic_';
  else Result := '_classic_era_';
  end;
end;

function SelectedFlavor(Index: Integer): Boolean;
var Game: String;
begin
  Game := GameChoice('');
  Result := (Game = 'all') or ((Game = 'forever') and (Index = 1)) or ((Game = 'retail') and (Index = 0));
end;

function OurCompanion(Directory: String): Boolean;
var Marker: AnsiString;
begin
  Result := not DirExists(Directory) and not FileExists(Directory);
  if not Result then
    if LoadStringFromFile(AddBackslash(Directory) + 'SpokenPlayersMac.toc', Marker) then
      Result := (Pos(#10 + '## Title: Spoken Players Mac' + #10, #10 + Marker) > 0) or
                (Pos(#10 + '## Title: Spoken Players Mac' + #13#10, #10 + Marker) > 0);
end;

function MainAddonKnown(Directory: String): Boolean;
begin
  if DirExists(Directory) then
    Result := FileExists(AddBackslash(Directory) + 'SpokenPlayers.toc')
  else
    Result := not FileExists(Directory);
end;

function AddonConflict: String;
var I: Integer; Directory: String;
begin
  Result := '';
  for I := 0 to 3 do begin
    if SelectedFlavor(I) then begin
      Directory := AddBackslash(WoWDirectory('')) + GameFlavor(I) + '\Interface\AddOns\SpokenPlayers';
      if not MainAddonKnown(Directory) then begin Result := Directory; Exit; end;
      Directory := Directory + 'Mac';
      if not OurCompanion(Directory) then begin Result := Directory; Exit; end;
    end;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var Handle: NativeInt; Conflict: String;
begin
  Result := '';
  if not IsWoWRoot(WoWDirectory('')) then begin
    Result := 'World of Warcraft was not found. Run the wizard to choose its folder, or pass /WOWDIR="C:\path\to\World of Warcraft".';
    Exit;
  end;
  Conflict := AddonConflict;
  if Conflict <> '' then begin
    Result := 'Refusing to overwrite an unrecognized addon folder: ' + Conflict;
    Exit;
  end;
  if FileExists(ExpandConstant('{app}\spoken_voice.dll')) then begin
    Handle := CreateFileW(ExpandConstant('{app}\spoken_voice.dll'), $40000000, 7, 0, 3, 0, 0);
    if Handle = -1 then Result := 'Close World of Warcraft and any application using the Spoken Players voices, then run setup again.'
    else CloseHandle(Handle);
  end;
end;

procedure RemoveSpokenVoices;
var Names: TArrayOfString; I: Integer; Marked: Cardinal;
begin
  if not RegGetSubkeyNames(HKLM64, '{#Tokens}', Names) then Exit;
  for I := 0 to GetArrayLength(Names) - 1 do
    if RegQueryDWordValue(HKLM64, '{#Tokens}\' + Names[I], 'SpokenGroupVoice', Marked) and (Marked = 1) then
      RegDeleteKeyIncludingSubkeys(HKLM64, '{#Tokens}\' + Names[I]);
end;

procedure CopyDirectory(Source, Destination: String);
var Found: TFindRec;
begin
  if not ForceDirectories(Destination) then RaiseException('Cannot create addon directory: ' + Destination);
  if FindFirst(AddBackslash(Source) + '*', Found) then begin
    try
      repeat
        if (Found.Name <> '.') and (Found.Name <> '..') then begin
          if Found.Attributes and FILE_ATTRIBUTE_DIRECTORY <> 0 then
            CopyDirectory(AddBackslash(Source) + Found.Name, AddBackslash(Destination) + Found.Name)
          else if not FileCopy(AddBackslash(Source) + Found.Name, AddBackslash(Destination) + Found.Name, False) then
            RaiseException('Cannot install addon file: ' + AddBackslash(Destination) + Found.Name);
        end;
      until not FindNext(Found);
    finally
      FindClose(Found);
    end;
  end;
end;

procedure InstallFreshAddon(Source, Destination, Parent: String);
var Stage: String;
begin
  if not ForceDirectories(Parent) then RaiseException('Cannot create addon directory: ' + Parent);
  { Create a unique sibling on the same volume; never reuse an unknown folder. }
  Stage := GenerateUniqueName(Parent, '.install');
  if Stage = '' then RaiseException('Cannot stage the addon in: ' + Parent);
  if not CreateDir(Stage) then RaiseException('Cannot create addon staging directory: ' + Stage);
  try
    CopyDirectory(Source, Stage);
    if DirExists(Destination) or FileExists(Destination) then
      RaiseException('The addon folder appeared during installation; it has been preserved: ' + Destination);
    if not RenameFile(Stage, Destination) then
      RaiseException('Cannot finish addon installation: ' + Destination);
  except
    { Only this attempt owns Stage; a failed copy never leaves a partial addon. }
    DelTree(Stage, True, True, True);
    RaiseException(GetExceptionMessage);
  end;
end;

procedure InstallAddons;
var I: Integer; Folder, Companion: String;
begin
  for I := 0 to 3 do begin
    Folder := AddBackslash(WoWDirectory('')) + GameFlavor(I);
    if DirExists(Folder) and SelectedFlavor(I) then begin
      Folder := AddBackslash(Folder) + 'Interface\AddOns';
      Companion := AddBackslash(Folder) + 'SpokenPlayersMac';
      if not OurCompanion(Companion) then
        RaiseException('Refusing to overwrite an unrecognized addon folder: ' + Companion);
      if not MainAddonKnown(AddBackslash(Folder) + 'SpokenPlayers') then
        RaiseException('Refusing to overwrite an unrecognized addon folder: ' + AddBackslash(Folder) + 'SpokenPlayers');
      if not DirExists(AddBackslash(Folder) + 'SpokenPlayers') then
        InstallFreshAddon(ExpandConstant('{app}\addons\SpokenPlayers'), AddBackslash(Folder) + 'SpokenPlayers', Folder);
      if not DirExists(Companion) then
        InstallFreshAddon(ExpandConstant('{app}\addons\SpokenPlayersMac'), Companion, Folder)
      else
        CopyDirectory(ExpandConstant('{app}\addons\SpokenPlayersMac'), Companion);
    end;
  end;
end;

function CertificateKey(Store, Thumbprint: String): String;
begin
  Result := 'SOFTWARE\Microsoft\SystemCertificates\' + Store + '\Certificates\' + Thumbprint;
end;

function CertificatePresent(Store, Thumbprint: String): Boolean;
begin
  Result := ValidThumbprint(Thumbprint) and RegKeyExists(HKLM64, CertificateKey(Store, Thumbprint));
end;

procedure DeleteOwnedCertificate(Store, Thumbprint: String);
var Code: Integer;
begin
  if not ValidThumbprint(Thumbprint) then Exit;
  if CertificatePresent(Store, Thumbprint) then begin
    if not Exec(ExpandConstant('{sys}\certutil.exe'), '-delstore ' + Store + ' ' + Thumbprint,
      '', SW_HIDE, ewWaitUntilTerminated, Code) then
      Log('Could not launch certificate removal for owned ' + Store + ' certificate ' + Thumbprint);
    { Wine certutil can be a no-op. Remove only this exact owned store entry. }
    if (RegKeyExists(HKCU, 'Software\Wine') or RegKeyExists(HKLM64, 'Software\Wine')) and CertificatePresent(Store, Thumbprint) then
      RegDeleteKeyIncludingSubkeys(HKLM64, CertificateKey(Store, Thumbprint));
    if CertificatePresent(Store, Thumbprint) then
      Log('Owned certificate remains in ' + Store + ': ' + Thumbprint);
  end;
end;

procedure AddCertificate(Store: String);
var Code: Integer;
begin
  if not Exec(ExpandConstant('{sys}\certutil.exe'), '-f -addstore ' + Store + ' "' +
    ExpandConstant('{app}\spoken_voice_engine.cer') + '"', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
    RaiseException('Could not trust the speech engine certificate in ' + Store + '. Setup did not finish.');
end;

procedure TrustEngine;
var RootMissing, PublisherMissing: Boolean;
begin
  RootAddedThisRun := False;
  PublisherAddedThisRun := False;
  RootMissing := not CertificatePresent('Root', '{#EngineThumbprint}');
  PublisherMissing := not CertificatePresent('TrustedPublisher', '{#EngineThumbprint}');
  NewRootOwned := RootMissing or
    ((CompareText(PreviousCertificate, '{#EngineThumbprint}') = 0) and PreviousRootOwned);
  NewPublisherOwned := PublisherMissing or
    ((CompareText(PreviousCertificate, '{#EngineThumbprint}') = 0) and PreviousPublisherOwned);
  if RootMissing then begin RootAddedThisRun := True; AddCertificate('Root'); end;
  if PublisherMissing then begin PublisherAddedThisRun := True; AddCertificate('TrustedPublisher'); end;
end;

procedure CommitCertificateOwnership;
begin
  if not RegWriteDWordValue(HKLM64, 'SOFTWARE\Spoken Players', 'OwnedRoot', Ord(NewRootOwned)) or
     not RegWriteDWordValue(HKLM64, 'SOFTWARE\Spoken Players', 'OwnedPublisher', Ord(NewPublisherOwned)) or
     not RegWriteStringValue(HKLM64, 'SOFTWARE\Spoken Players', 'Certificate', '{#EngineThumbprint}') then
    RaiseException('Could not record ownership of the speech engine certificate.');
  if CompareText(PreviousCertificate, '{#EngineThumbprint}') <> 0 then begin
    if PreviousRootOwned then DeleteOwnedCertificate('Root', PreviousCertificate);
    if PreviousPublisherOwned then DeleteOwnedCertificate('TrustedPublisher', PreviousCertificate);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then RemoveSpokenVoices;
  if CurStep = ssPostInstall then begin
    try
      TrustEngine;
      InstallAddons;
      CommitCertificateOwnership;
    except
      { Preserve pre-existing trust. Undo only entries newly added by this attempt. }
      if RootAddedThisRun then DeleteOwnedCertificate('Root', '{#EngineThumbprint}');
      if PublisherAddedThisRun then DeleteOwnedCertificate('TrustedPublisher', '{#EngineThumbprint}');
      RaiseException(GetExceptionMessage);
    end;
  end;
end;

procedure RemoveUnchangedCompanion;
var Root, FileName, Target: String; Flavors, Files: TArrayOfString; I, J: Integer;
begin
  if not RegQueryStringValue(HKLM64, 'SOFTWARE\Spoken Players', 'WoWDirectory', Root) then Exit;
  SetArrayLength(Flavors, 4);
  Flavors[0] := '_retail_'; Flavors[1] := '_forever_'; Flavors[2] := '_classic_'; Flavors[3] := '_classic_era_';
  SetArrayLength(Files, 3);
  Files[0] := 'SpokenPlayersMac.toc'; Files[1] := 'Library.lua'; Files[2] := 'Native.lua';
  for I := 0 to GetArrayLength(Flavors) - 1 do begin
    Target := AddBackslash(Root) + Flavors[I] + '\Interface\AddOns\SpokenPlayersMac';
    for J := 0 to GetArrayLength(Files) - 1 do begin
      FileName := ExpandConstant('{app}\addons\SpokenPlayersMac\') + Files[J];
      if FileExists(FileName) and FileExists(AddBackslash(Target) + Files[J]) then
        if CompareText(GetSHA256OfFile(FileName), GetSHA256OfFile(AddBackslash(Target) + Files[J])) = 0 then
          DeleteFile(AddBackslash(Target) + Files[J]);
    end;
    RemoveDir(Target);
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then begin
    ReadCertificateOwnership;
    RemoveUnchangedCompanion;
    RemoveSpokenVoices;
    if PreviousRootOwned then DeleteOwnedCertificate('Root', PreviousCertificate);
    if PreviousPublisherOwned then DeleteOwnedCertificate('TrustedPublisher', PreviousCertificate);
  end;
end;
