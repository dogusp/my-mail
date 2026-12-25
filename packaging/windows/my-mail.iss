; my-mail's installer for Windows (Inno Setup, inno.txt). build.sh compiles it:
;
;   ISCC /DVersion=<x.y.z> /DNumbers=<x.y.z.0> /DBundle=<the folder to install> /O<where to> my-mail.iss
;
; For one user, without administrator rights: into %LOCALAPPDATA%\Programs\my-mail, and all it writes to the registry is
; that user's. The mail is in another folder, %LOCALAPPDATA%\my-mail, which an update never touches. Nothing is deleted but what an installed
; my-mail wrote: its files are listed in my-mail.files, and Setup refuses a folder with other files in it unless
; my-mail is installed there. Who removes my-mail
; is asked whether the mail goes too; without an answer (/VERYSILENT) it stays, unless /REMOVEMAIL says otherwise.

#define Name "my-mail"
#define Publisher "dogusp"
#define Id "io.github.dogusp.my-mail"
#define Site "https://github.com/dogusp/my-mail"
; What a link is opened by: a class of our own, which the list of default programs names.
#define LinkClass "my-mail.Url.mailto"
; The same for a message that is a file.
#define FileClass "my-mail.File.eml"

[Setup]
AppId={#Id}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name} {#Version}
AppPublisher={#Publisher}
AppPublisherURL={#Site}
AppSupportURL={#Site}/issues
AppUpdatesURL={#Site}/releases
VersionInfoVersion={#Numbers}
PrivilegesRequired=lowest
SetupArchitecture=x64
ArchitecturesAllowed=x64compatible
; Qt 6.12: Windows 10, version 1809.
MinVersion=10.0.17763
DefaultDirName={userpf}\{#Name}
; Another folder can still be given (/DIR=); PrepareToInstall looks at it.
DisableDirPage=yes
DisableProgramGroupPage=yes
UninstallDisplayName={#Name}
UninstallDisplayIcon={app}\{#Name}.exe
SetupIconFile=my-mail.ico
OutputBaseFilename={#Name}-{#Version}-x86_64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern dynamic
ChangesAssociations=yes
; A running my-mail is asked to close, as it is when the user signs out; it finishes what it writes.
CloseApplications=yes
RestartApplications=no
TimeStampsInUTC=yes

[Files]
Source: "{#Bundle}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
; With the id Windows knows my-mail's notifications and its button on the taskbar by.
Name: "{userprograms}\{#Name}"; Filename: "{app}\{#Name}.exe"; AppUserModelID: "{#Id}"; Comment: "Mail and calendar"

[Registry]
; The name and the picture of our notifications (crates/system/src/notifications/windows.rs).
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\{#Id}"; ValueType: string; ValueName: "DisplayName"; ValueData: "{#Name}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\{#Id}"; ValueType: string; ValueName: "IconUri"; ValueData: "{app}\my-mail.png"
; my-mail among the programs the user can choose for mail links, in Settings. It never makes itself the default.
Root: HKCU; Subkey: "Software\Classes\{#LinkClass}"; ValueType: string; ValueData: "Mail address"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\{#LinkClass}"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\{#LinkClass}\DefaultIcon"; ValueType: string; ValueData: "{app}\{#Name}.exe,0"
Root: HKCU; Subkey: "Software\Classes\{#LinkClass}\shell\open\command"; ValueType: string; ValueData: """{app}\{#Name}.exe"" ""%1"""
Root: HKCU; Subkey: "Software\{#Name}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\{#Name}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#Name}"
Root: HKCU; Subkey: "Software\{#Name}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Mail and calendar"
Root: HKCU; Subkey: "Software\{#Name}\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\{#Name}.exe,0"
Root: HKCU; Subkey: "Software\{#Name}\Capabilities\UrlAssociations"; ValueType: string; ValueName: "mailto"; ValueData: "{#LinkClass}"
; And for messages that are files: one of the programs under "Open with".
Root: HKCU; Subkey: "Software\Classes\{#FileClass}"; ValueType: string; ValueData: "Mail message"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\{#FileClass}\DefaultIcon"; ValueType: string; ValueData: "{app}\{#Name}.exe,0"
Root: HKCU; Subkey: "Software\Classes\{#FileClass}\shell\open\command"; ValueType: string; ValueData: """{app}\{#Name}.exe"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\.eml\OpenWithProgids"; ValueType: string; ValueName: "{#FileClass}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\{#Name}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".eml"; ValueData: "{#FileClass}"
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#Name}"; ValueData: "Software\{#Name}\Capabilities"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#Name}.exe"; Description: "Start {#Name}"; Flags: nowait postinstall skipifsilent

[Code]
const
  { Written by build.sh: the id, then every file of the bundle by its path in it. }
  ListName = 'my-mail.files';
  IsALink = $400; { FILE_ATTRIBUTE_REPARSE_POINT }

var
  MailGoes: Boolean;
  KeysAreNamed: Boolean;
  { What the my-mail that is installed over wrote. }
  Before: TStringList;

{ The container the two helpers without rights run in (crates/confine), and that Windows writes no reports about them. }
function DeleteAppContainerProfile(Name: String): HResult;
  external 'DeleteAppContainerProfile@userenv.dll stdcall delayload uninstallonly';
function WerRemoveExcludedApplication(Name: String; AllUsers: BOOL): HResult;
  external 'WerRemoveExcludedApplication@wer.dll stdcall delayload uninstallonly';

{ Windows lets nobody write to a program that runs. }
function IsRunning: Boolean;
var
  Running: TFileStream;
begin
  Result := False;
  if not FileExists(ExpandConstant('{app}\{#Name}.exe')) then
    Exit;
  try
    Running := TFileStream.Create(ExpandConstant('{app}\{#Name}.exe'), fmOpenReadWrite);
    Running.Free;
  except
    Result := True;
  end;
end;

{ Whether Windows knows my-mail to be installed in this folder. }
function IsOurs(Folder: String): Boolean;
var
  Place: String;
begin
  Result := RegQueryStringValue(HKCU, 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{#Id}_is1', 'Inno Setup: App Path', Place)
    and (CompareText(RemoveBackslashUnlessRoot(Place), RemoveBackslashUnlessRoot(Folder)) = 0);
end;

{ The files of the my-mail in this folder. Nothing when none is there, or when its list is gone: then nobody knows what is
  its own, and nothing is deleted. }
function FilesOfOurs(Folder: String): TStringList;
begin
  Result := TStringList.Create;
  if not IsOurs(Folder) or not FileExists(AddBackslash(Folder) + ListName) then
    Exit;
  Result.LoadFromFile(AddBackslash(Folder) + ListName);
  if (Result.Count = 0) or (Result[0] <> '{#Id}') then
    Result.Clear;
end;

function GetFileVersionInfoSize(Name: String; var Unused: DWORD): DWORD;
  external 'GetFileVersionInfoSizeW@version.dll stdcall setuponly';
function GetFileVersionInfo(Name: String; Unused, Size: DWORD; Data: String): BOOL;
  external 'GetFileVersionInfoW@version.dll stdcall setuponly';

{ Whether a program says this about itself in its version: my-mail.rc, or the like of another. }
function Says(Data, What, Wanted: String): Boolean;
var
  At: Integer;
begin
  { #1 stands before each name whose value is a text. }
  At := Pos(#1 + What + #0, Data);
  Result := At > 0;
  if not Result then
    Exit;
  At := At + 1 + Length(What);
  { Zeros in between: each value begins at a multiple of four. }
  while (At <= Length(Data)) and (Data[At] = #0) do
    At := At + 1;
  Result := Copy(Data, At, Length(Wanted) + 1) = Wanted + #0;
end;

{ Whether my-mail.exe is in the folder, and is our program. The entry about it in the registry can be older than what is there. }
function HasOurProgram(Folder: String): Boolean;
var
  Program_, Data: String;
  Size, Unused: DWORD;
begin
  Result := False;
  Program_ := AddBackslash(Folder) + '{#Name}.exe';
  Size := GetFileVersionInfoSize(Program_, Unused);
  if (Size = 0) or (Size > 65536) then
    Exit;
  { A character has two bytes: there is room for twice as much. }
  Data := StringOfChar(#0, Size);
  if GetFileVersionInfo(Program_, 0, Size, Data) then
    Result := Says(Data, 'ProductName', '{#Name}') and Says(Data, 'CompanyName', '{#Publisher}');
end;

function IsEmpty(Folder: String): Boolean;
var
  Found: TFindRec;
begin
  Result := not FileExists(Folder);
  if FindFirst(AddBackslash(Folder) + '*', Found) then
  try
    repeat
      if (Found.Name <> '.') and (Found.Name <> '..') then
        Result := False;
    until not FindNext(Found);
  finally
    FindClose(Found);
  end;
end;

{ Also without a window: then the words are in the log, and Setup ends with 7. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Folder, Mail: String;
begin
  Result := '';
  Folder := RemoveBackslashUnlessRoot(ExpandConstant('{app}'));
  Mail := ExpandConstant('{localappdata}\{#Name}');
  if Pos(Lowercase(AddBackslash(Mail)), Lowercase(AddBackslash(Folder))) = 1 then
  begin
    Result := 'my-mail keeps your mail in ' + Mail + ', so it can''t be installed there.';
    Exit;
  end;
  Before := FilesOfOurs(Folder);
  { A my-mail without its list is damaged, and installing over it mends that. But it has to be there: what else is in the
    folder could have names like ours, and would be written over. }
  if (Before.Count = 0) and not IsEmpty(Folder) and not (IsOurs(Folder) and HasOurProgram(Folder)) then
    Result := 'There are other files in ' + Folder + '. my-mail doesn''t mix with them: move them away, then start this again.';
end;

{ Removes one file of the my-mail before, and the folders it leaves empty. }
procedure RemoveOld(Folder, Name: String);
var
  Found: TFindRec;
  Part, Parent: String;
  Number: Integer;
begin
  { The list was written by build.sh. Whatever does not look like it is left alone. }
  if (Name = '') or (Name[1] = '\') or (Pos(':', Name) > 0) or (Pos('/', Name) > 0) or (Pos('..', Name) > 0) then
    Exit;
  { Nor is anything deleted through a link to another folder. }
  for Number := 2 to Length(Name) do
    if Name[Number] = '\' then
    begin
      Part := Copy(Name, 1, Number - 1);
      if not FindFirst(AddBackslash(Folder) + Part, Found) then
        Exit;
      try
        if (Found.Attributes and IsALink) <> 0 then
          Exit;
      finally
        FindClose(Found);
      end;
    end;
  if not DeleteFile(AddBackslash(Folder) + Name) then
    Log('Left behind: ' + Name);
  Parent := ExtractFileDir(Name);
  while (Parent <> '') and RemoveDir(AddBackslash(Folder) + Parent) do
    Parent := ExtractFileDir(Parent);
end;

{ What the my-mail before had and this one hasn't goes when the new one is there. }
procedure CurStepChanged(Step: TSetupStep);
var
  Now: TStringList;
  Number: Integer;
begin
  if (Step <> ssPostInstall) or (Before.Count = 0) then
    Exit;
  Now := TStringList.Create;
  Now.LoadFromFile(ExpandConstant('{app}\') + ListName);
  Now.Sorted := True;
  for Number := 1 to Before.Count - 1 do
    if Now.IndexOf(Before[Number]) < 0 then
      RemoveOld(ExpandConstant('{app}'), Before[Number]);
end;

function IsAsked(Option: String): Boolean;
var
  Number: Integer;
begin
  Result := False;
  for Number := 1 to ParamCount do
    if CompareText(ParamStr(Number), Option) = 0 then
      Result := True;
end;

function InitializeUninstall: Boolean;
var
  Code: Integer;
  Named: String;
begin
  Result := True;
  while Result and IsRunning do
    Result := SuppressibleMsgBox('my-mail is running. Close it, then go on.', mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
  if not Result then
    Exit;
  MailGoes := IsAsked('/REMOVEMAIL');
  { Private keys go only if the question named them: not when nobody is asked, and not when it could not be found out. }
  KeysAreNamed := False;
  if not MailGoes then
  begin
    Named := '';
    if Exec(ExpandConstant('{app}\{#Name}.exe'), '--has-keys', '', SW_HIDE, ewWaitUntilTerminated, Code) then
      KeysAreNamed := Code = 1;
    if KeysAreNamed then
      Named := 'This also deletes your keys for encrypted mail. ' +
        'Without a backup of them, that mail can''t be read again.' + #13#10 + #13#10;
    MailGoes := SuppressibleMsgBox('Remove your mail from this computer too?' + #13#10 + #13#10 +
      'This deletes the copy of your mail, your settings and the saved sign-ins, also drafts and mail that have not ' +
      'reached the server yet. What is on the server stays there.' + #13#10 + #13#10 + Named +
      'With "No" it is all there again when you install my-mail again.',
      mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES;
  end;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Code: Integer;
  Option: String;
begin
  if Step <> usUninstall then
    Exit;
  { Whatever was not made is not there: nothing to be told of. }
  try
    DeleteAppContainerProfile('my-mail.helper');
    WerRemoveExcludedApplication('my-mail-seal.exe', False);
    WerRemoveExcludedApplication('my-mail-pst.exe', False);
  except
    Log(GetExceptionMessage);
  end;
  if not MailGoes then
    Exit;
  { my-mail knows which files are its own (app/src/uninstall.rs); the uninstaller deletes nothing out there itself. }
  Option := '--remove-everything';
  if KeysAreNamed then
    Option := '--remove-everything-and-keys';
  repeat
    if not Exec(ExpandConstant('{app}\{#Name}.exe'), Option, '', SW_HIDE, ewWaitUntilTerminated, Code) then
      Code := 3;
    { 4: it was started again meanwhile, and nothing was touched. }
  until (Code <> 4) or
    (SuppressibleMsgBox('my-mail is running. Close it, then go on.', mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY);
  if (Code < 0) or (Code > 3) then
    Code := 3;
  if (Code and 1) <> 0 then
    SuppressibleMsgBox('The saved sign-ins could not be removed. You find them in Windows'' Credential Manager.',
      mbError, MB_OK, IDOK);
  if (Code and 2) <> 0 then
    SuppressibleMsgBox('Some of your mail could not be removed. It is in ' + ExpandConstant('{localappdata}\{#Name}') + '.',
      mbError, MB_OK, IDOK);
end;
