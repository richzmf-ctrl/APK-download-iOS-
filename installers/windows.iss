; ZMF Hosting Engine installer (Inno Setup 6)
[Setup]
AppId={{6E0B1C7B-3C52-4A53-9B0C-2F1B7E1D5A10}
AppName=ZMF Hosting Engine
AppVersion=0.1.0
AppPublisher=ZMF Technologies
DefaultDirName={autopf}\ZMF Hosting Engine
DefaultGroupName=ZMF Server Hosting
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
PrivilegesRequired=admin
OutputDir=..\dist
OutputBaseFilename=ZMF-Hosting-Engine-Setup-0.1.0
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayName=ZMF Hosting Engine

[Tasks]
Name: service; Description: "Run in the background, even when nobody is signed in (recommended)"
Name: firewall; Description: "Allow the phone app and players on private networks through Windows Firewall"

[Files]
Source: "..\target\release\zmf-engine.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\apps\windows\README.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Pair a Phone"; Filename: "{cmd}"; Parameters: "/k """"{app}\zmf-engine.exe"" pair"""; AfterInstall: RunAsAdmin(ExpandConstant('{group}\Pair a Phone.lnk'))
Name: "{group}\Engine Setup"; Filename: "{cmd}"; Parameters: "/k """"{app}\zmf-engine.exe"" setup"""; AfterInstall: RunAsAdmin(ExpandConstant('{group}\Engine Setup.lnk'))
Name: "{group}\Uninstall ZMF Hosting Engine"; Filename: "{uninstallexe}"

[Run]
Filename: "{app}\zmf-engine.exe"; Parameters: "service install"; StatusMsg: "Installing the background service..."; Flags: runhidden waituntilterminated; Tasks: service
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""ZMF Hosting Engine"" dir=in action=allow protocol=TCP localport=8443,25565-25664 profile=private,domain"; Flags: runhidden; Tasks: firewall
Filename: "{cmd}"; Parameters: "/k """"{app}\zmf-engine.exe"" pair"""; Description: "Pair a phone now"; Flags: postinstall nowait skipifsilent

[UninstallRun]
Filename: "{app}\zmf-engine.exe"; Parameters: "service uninstall"; Flags: runhidden waituntilterminated; RunOnceId: "service"

[Code]
{ Creating a pairing code writes to the protected data folder, so these shortcuts ask for elevation. }
procedure RunAsAdmin(Path: String);
var
  S: TFileStream;
  B: AnsiString;
begin
  S := TFileStream.Create(Path, fmOpenReadWrite);
  try
    S.Seek(21, soFromBeginning);
    SetLength(B, 1);
    S.ReadBuffer(B, 1);
    B[1] := Chr(Ord(B[1]) or $20);
    S.Seek(-1, soFromCurrent);
    S.WriteBuffer(B, 1);
  finally
    S.Free;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  R: Integer;
begin
  { Upgrades: servers are stopped cleanly before the program file is replaced. }
  if FileExists(ExpandConstant('{app}\zmf-engine.exe')) then
    Exec(ExpandConstant('{app}\zmf-engine.exe'), 'service stop', '', SW_HIDE, ewWaitUntilTerminated, R);
  Result := '';
end;
