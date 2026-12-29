# Instala, abre e remove o pacote da Microsoft Store, conferindo cada etapa.
#
# Feito para uma máquina descartável: a loja é quem assina o pacote de verdade, e aqui ele é assinado
# com um certificado feito na hora, em que a máquina passa a confiar.

param([Parameter(Mandatory)] [string] $Pacote, [string] $Imagem = 'loja.png')

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
if (-not $env:CI) { throw 'Este teste muda os certificados do computador. Para rodá-lo mesmo assim, defina CI=true.' }

function Conferir([string] $oque, $resultado) {
    if (-not $resultado) { throw "FALHOU: $oque" }
    Write-Host "ok: $oque"
}

function Esperar([int] $segundos, [scriptblock] $condicao) {
    $relogio = [Diagnostics.Stopwatch]::StartNew()
    while ($relogio.Elapsed.TotalSeconds -lt $segundos) {
        if ($r = & $condicao) { return $r }
        Start-Sleep -Milliseconds 200
    }
}

# No PowerShell 7, estes comandos rodam no Windows PowerShell, e só textos passam de um para o outro.
Import-Module Appx, PKI -UseWindowsPowerShell -WarningAction SilentlyContinue
$kit = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\signtool.exe" |
    Sort-Object { [version] $_.Directory.Parent.Name } | Select-Object -Last 1 -ExpandProperty DirectoryName
$temporaria = New-Item -ItemType Directory (Join-Path ([IO.Path]::GetTempPath()) "loja-$PID")
$assinado = Copy-Item $Pacote "$temporaria\app.msix" -PassThru
& "$kit\makeappx.exe" unpack /p $assinado /d "$temporaria\aberto" /o | Out-Null
$manifesto = [xml](Get-Content "$temporaria\aberto\AppxManifest.xml")
$identidade = $manifesto.Package.Identity
$aplicativo = $manifesto.Package.Applications.Application

$certificado = New-SelfSignedCertificate -Type Custom -Subject $identidade.Publisher -KeyUsage DigitalSignature `
    -CertStoreLocation Cert:\CurrentUser\My -TextExtension '2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}'
Export-Certificate -Cert "Cert:\CurrentUser\My\$($certificado.Thumbprint)" -FilePath "$temporaria\app.cer" | Out-Null
Import-Certificate -FilePath "$temporaria\app.cer" -CertStoreLocation Cert:\LocalMachine\TrustedPeople | Out-Null
& "$kit\signtool.exe" sign /q /fd SHA256 /sha1 $certificado.Thumbprint $assinado

Add-AppxPackage "$assinado"
$instalado = Get-AppxPackage $identidade.Name
Conferir "instalado: $($instalado.PackageFullName)" $instalado
Conferir 'a família é a reservada na loja' ($instalado.PackageFamilyName -like '*_eqa27w0sqe83g')

Start-Process "shell:AppsFolder\$($instalado.PackageFamilyName)!$($aplicativo.Id)"
$nome = [IO.Path]::GetFileNameWithoutExtension($aplicativo.Executable)
$processo = Esperar 40 { Get-Process $nome -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0 | Select-Object -First 1 }
if (-not $processo) {
    Get-WinEvent -FilterHashtable @{ LogName = 'Application'; StartTime = (Get-Date).AddMinutes(-2) } -ErrorAction SilentlyContinue |
        Where-Object ProviderName -in 'Application Error', 'Windows Error Reporting' | Select-Object -First 3 | Format-List TimeCreated, Message | Out-Host
}
Conferir 'a janela abriu' $processo
Conferir 'quem abriu foi o pacote' ($processo.Path -like "$($instalado.InstallLocation)\*")

Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
$janela = [Windows.Automation.AutomationElement]::FromHandle($processo.MainWindowHandle)
$botoes = [Windows.Automation.PropertyCondition]::new(
    [Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Button)
$achados = Esperar 20 { $b = $janela.FindAll('Descendants', $botoes); if ($b.Count -gt 3) { $b } }
Conferir "a interface apareceu, com $($achados.Count) botões" $achados
Start-Sleep 3
$tela = [Windows.Forms.Screen]::PrimaryScreen.Bounds
$foto = [Drawing.Bitmap]::new($tela.Width, $tela.Height)
[Drawing.Graphics]::FromImage($foto).CopyFromScreen($tela.Location, [Drawing.Point]::Empty, $tela.Size)
$foto.Save((Join-Path $PWD $Imagem))
$processo.Refresh()
Conferir 'continua aberto' (-not $processo.HasExited)

$processo | Stop-Process -Force
Remove-AppxPackage $instalado.PackageFullName
Conferir 'removido' (-not (Get-AppxPackage $identidade.Name))
