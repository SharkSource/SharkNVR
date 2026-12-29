# Gera o pacote da Microsoft Store em target\loja. Sai sem assinatura: quem assina é a loja.
#
# O executável é o mesmo do instalador; o app percebe sozinho que está em um pacote.

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location (Split-Path $PSScriptRoot)

$app = 'SharkNVR'
$projeto = (cargo metadata --format-version 1 --no-deps --locked | ConvertFrom-Json).packages[0]
$versao = "$($projeto.version).0" # o quarto número é da loja

$pronta = 'target\pacotes\x64'
if (-not (Test-Path "$pronta\$app.exe")) { throw 'Rode antes ferramentas\empacotar.ps1.' }
$saida = Join-Path $PWD 'target\loja'
if (Test-Path $saida) { Remove-Item $saida -Recurse -Force }
$pasta = Join-Path $saida 'x64'
Copy-Item $pronta $pasta -Recurse
Copy-Item loja\imagens $pasta -Recurse
$manifesto = [IO.File]::ReadAllText("$PWD\loja\AppxManifest.xml")
if (-not $manifesto.Contains('Version="1.0.0.0"')) { throw 'O manifesto não tem o lugar da versão.' }

$kit = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" |
    Sort-Object { [version] $_.Directory.Parent.Name } | Select-Object -Last 1 -ExpandProperty DirectoryName
if (-not $kit) { throw 'O Windows SDK não foi encontrado.' }

# Dentro de um pacote, o Windows procura os componentes no manifesto do pacote, e não no que vai
# embutido no executável, usado pelo instalador: a lista sai dele.
$embutido = Join-Path $saida 'embutido.manifest'
& "$kit\mt.exe" -nologo "-inputresource:$pasta\$app.exe;#1" "-out:$embutido"
$componentes = foreach ($arquivo in ([xml](Get-Content $embutido)).SelectNodes('//*[local-name()="file"]')) {
    $nome = $arquivo.GetAttribute('name')
    $classes = $arquivo.SelectNodes('*[local-name()="activatableClass"]')
    if (-not $classes.Count -or -not (Test-Path "$pasta\$nome")) { continue }
    '    <Extension Category="windows.activatableClass.inProcessServer">'
    '      <InProcessServer>'
    "        <Path>$nome</Path>"
    foreach ($classe in $classes) {
        "        <ActivatableClass ActivatableClassId=`"$($classe.GetAttribute('name'))`" ThreadingModel=`"both`" />"
    }
    '      </InProcessServer>'
    '    </Extension>'
}
if (-not $componentes) { throw 'O executável não traz a lista de componentes do Windows App Runtime.' }
$manifesto = $manifesto.Replace('</Package>', "  <Extensions>`n$($componentes -join "`n")`n  </Extensions>`n</Package>")
[IO.File]::WriteAllText("$pasta\AppxManifest.xml", $manifesto.Replace('Version="1.0.0.0"', "Version=`"$versao`""))

# O índice de recursos junta as imagens de cada tamanho e os índices do Windows App Runtime. É feito
# à parte, só com eles: os arquivos que esses índices já citam entrariam duas vezes.
$fonte = Join-Path $saida 'indice'
New-Item -ItemType Directory $fonte | Out-Null
Copy-Item "$pasta\imagens", "$pasta\*.pri" $fonte -Recurse
$indice = Join-Path $saida 'priconfig.xml'
& "$kit\makepri.exe" createconfig /cf $indice /dq pt-BR /pv 10.0.0 /o | Out-Null
$xml = [xml](Get-Content $indice)
$xml.SelectNodes('//packaging') | ForEach-Object { [void] $_.ParentNode.RemoveChild($_) }
$xml.Save($indice)
& "$kit\makepri.exe" new /pr $fonte /cf $indice /mn "$pasta\AppxManifest.xml" /of "$saida\resources.pri" /o | Out-Null
Move-Item "$saida\resources.pri" $pasta -Force

$pacote = Join-Path $saida "$($app.ToLower())-$($projeto.version)-loja-x64.msix"
& "$kit\makeappx.exe" pack /d $pasta /p $pacote /o | Out-Null
"$pacote ($([math]::Round((Get-Item $pacote).Length / 1MB, 1)) MB), versão $versao"
