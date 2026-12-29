; Instalador do SharkNVR (Inno Setup 6), gerado por ferramentas\empacotar.ps1.
;
; Instala só para o usuário atual, sem pedir administrador. O Windows App Runtime vai junto.

#ifndef Versao
  #error Defina a versão: /DVersao=1.2.3
#endif
#ifndef Pacotes
  #error Defina a pasta dos pacotes: /DPacotes=C:\...\target\pacotes
#endif

[Setup]
AppId={{BE0D54BC-E0D8-41D3-9B41-4F44AEC4064C}
AppName=SharkNVR
AppVersion={#Versao}
AppPublisher=SharkSource
AppPublisherURL=https://github.com/SharkSource/SharkNVR
AppSupportURL=https://github.com/SharkSource/SharkNVR/issues
VersionInfoVersion={#Versao}
DefaultDirName={localappdata}\Programs\SharkNVR
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
MinVersion=10.0.17763
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no
OutputDir={#Pacotes}
OutputBaseFilename=sharknvr-{#Versao}-instalador
SetupIconFile=..\assets\sharknvr.ico
UninstallDisplayIcon={app}\SharkNVR.exe
UninstallDisplayName=SharkNVR
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

[Languages]
Name: "ptbr"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"

[Tasks]
Name: "area"; Description: "Criar um atalho na área de trabalho"; Flags: unchecked

[InstallDelete]
; O Windows App Runtime da versão anterior pode ter outros arquivos.
Type: files; Name: "{app}\*.dll"
Type: files; Name: "{app}\*.pri"
; Até a 0.1.2, o atalho ficava fora da pasta SharkApps.
Type: files; Name: "{userprograms}\SharkNVR.lnk"

[Files]
Source: "{#Pacotes}\x64\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{userprograms}\SharkApps\SharkNVR"; Filename: "{app}\SharkNVR.exe"
Name: "{userdesktop}\SharkNVR"; Filename: "{app}\SharkNVR.exe"; Tasks: area

; Fica quando ainda há outro app nela.
[UninstallDelete]
Type: dirifempty; Name: "{userprograms}\SharkApps"
; O instalador que a atualização baixou.
Type: filesandordirs; Name: "{localappdata}\SharkNVR\atualizacao"

[Run]
Filename: "{app}\SharkNVR.exe"; Description: "Abrir o SharkNVR"; Flags: nowait postinstall skipifsilent
Filename: "{app}\SharkNVR.exe"; Parameters: "{code:OQueAbrir}"; Flags: nowait skipifnotsilent; Check: PediuParaAbrir

[Code]
{ O app aberto no meio da troca vê o aviso "instalando", deixa em "reabrir" o que era para abrir e sai;
  veja src\atualizacao.rs. }
function Atualizacao(Nome: String): String;
begin
  Result := ExpandConstant('{localappdata}\SharkNVR\atualizacao\') + Nome;
end;

function PediuParaAbrir: Boolean;
begin
  DeleteFile(Atualizacao('instalando'));
  Result := (ExpandConstant('{param:ABRIR|0}') = '1') or FileExists(Atualizacao('reabrir'));
end;

function OQueAbrir(Parametro: String): String;
var
  Texto: AnsiString;
begin
  Result := '';
  if LoadStringFromFile(Atualizacao('reabrir'), Texto) then
    Result := UTF8Decode(Texto);
  DeleteFile(Atualizacao('reabrir'));
end;

procedure DeinitializeSetup;
begin
  DeleteFile(Atualizacao('instalando'));
  DeleteFile(Atualizacao('reabrir'));
end;

{ Primeiro pede para fechar; só depois força. }
procedure EncerrarPrograma;
var
  Codigo, Vez: Integer;
begin
  for Vez := 1 to 8 do
  begin
    if not Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM SharkNVR.exe', '', SW_HIDE, ewWaitUntilTerminated, Codigo) or (Codigo <> 0) then
      Break;
    Sleep(500);
  end;
  { O que sobra não respondeu ou é o ajudante da atualização, que não tem janela. }
  if Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM SharkNVR.exe', '', SW_HIDE, ewWaitUntilTerminated, Codigo) and (Codigo = 0) then
    Sleep(500);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  EncerrarPrograma;
  DeleteFile(Atualizacao('reabrir'));
  ForceDirectories(Atualizacao(''));
  SaveStringToFile(Atualizacao('instalando'), '', False);
end;

procedure CurUninstallStepChanged(Etapa: TUninstallStep);
var
  Dados: String;
begin
  if Etapa = usUninstall then
    EncerrarPrograma;
  if Etapa = usPostUninstall then
  begin
    Dados := ExpandConstant('{localappdata}\SharkNVR');
    if DirExists(Dados) and (SuppressibleMsgBox('Apagar também as câmeras e as configurações do SharkNVR? As suas gravações e fotos não são tocadas.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES) then
      DelTree(Dados, True, True, True);
  end;
end;
