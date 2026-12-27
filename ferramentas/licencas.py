"""Reúne as licenças dos componentes que vão dentro do executável.

Uso: python ferramentas/licencas.py SAIDA.txt
"""

import glob
import json
import os
import subprocess
import sys


LICENCAS = os.path.join(os.path.dirname(__file__), "..", "instalador", "licencas")
ALVO = "x86_64-pc-windows-msvc"
COMPONENTES = {
    "windowsappsdk": "Windows App SDK (Microsoft)",
    "webview2": "WebView2 (Microsoft)",
    "fidelityfx": "FidelityFX Super Resolution 1.0 (AMD), nos filtros do realce",
    "artcnn": "ArtCNN C4F16 (João Chrisóstomo), a rede do nível Máximo",
}


def executar(*comando):
    return subprocess.run(comando, check=True, capture_output=True, encoding="utf-8").stdout


def ler(caminho):
    with open(caminho, encoding="utf-8") as arquivo:
        return arquivo.read().replace("\r\n", "\n").strip()


def do_executavel(dados):
    """Dependências normais, sem as que só rodam durante a compilação."""
    pacotes = {p["id"]: p for p in dados["packages"]}
    nos = {n["id"]: n for n in dados["resolve"]["nodes"]}
    raiz = dados["resolve"]["root"]
    vistos, fila = set(), [raiz]
    while fila:
        atual = fila.pop()
        if atual in vistos:
            continue
        vistos.add(atual)
        for dep in nos[atual]["deps"]:
            normal = any(tipo["kind"] is None for tipo in dep["dep_kinds"])
            macro = any("proc-macro" in alvo["kind"] for alvo in pacotes[dep["pkg"]]["targets"])
            if normal and not macro:
                fila.append(dep["pkg"])
    vistos.discard(raiz)
    return sorted((pacotes[i] for i in vistos), key=lambda p: p["name"])


def guardada(nome):
    """Para os pacotes que saem sem o texto da licença, uma cópia da do repositório deles."""
    caminho = os.path.join(LICENCAS, "crates", f"{nome}.txt")
    return caminho if os.path.exists(caminho) else None


def licenca(pasta):
    nomes = sorted(os.listdir(pasta))
    mit = [n for n in nomes if n.lower().startswith("license-mit")]
    outras = [n for n in nomes if n.lower().startswith(("licen", "copying"))]
    return os.path.join(pasta, (mit or outras)[0]) if mit or outras else None


def main(saida):
    dados = json.loads(executar("cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", ALVO))
    textos, faltando = {}, []
    pacotes = do_executavel(dados)
    for pacote in pacotes:
        # Alguns pacotes saem sem o texto da licença: vale o de outro do mesmo repositório, sob a mesma licença.
        irmaos = [
            p
            for p in pacotes
            if pacote["repository"] and (p["repository"], p["license"]) == (pacote["repository"], pacote["license"])
        ]
        achados = (licenca(os.path.dirname(p["manifest_path"])) for p in [pacote, *irmaos])
        arquivo = next(filter(None, achados), None) or guardada(pacote["name"])
        nome = f'{pacote["name"]} {pacote["version"]}'
        if arquivo:
            textos.setdefault(ler(arquivo), []).append(nome)
        else:
            faltando.append(nome)

    rust = executar("rustc", "--print", "sysroot").strip()
    padrao = sorted(glob.glob(f"{rust}/share/doc/**/LICENSE-MIT*", recursive=True))
    if padrao:
        textos.setdefault(ler(padrao[0]), []).append("Biblioteca padrão do Rust")
    else:
        faltando.append("Biblioteca padrão do Rust")
    if faltando:
        sys.exit("sem licença encontrada: " + ", ".join(faltando))

    for arquivo in sorted(n for n in os.listdir(LICENCAS) if n.endswith(".txt")):
        nome = next(n for parte, n in COMPONENTES.items() if parte in arquivo)
        textos.setdefault(ler(os.path.join(LICENCAS, arquivo)), []).append(nome)

    linha = "=" * 80
    with open(saida, "w", encoding="utf-8", newline="\r\n") as arquivo:
        arquivo.write("O SharkNVR inclui os componentes abaixo, cada um sob a sua licença.\n")
        arquivo.write("O código-fonte das bibliotecas em Rust está em https://crates.io, pelo nome e pela versão.\n")
        for texto, nomes in textos.items():
            arquivo.write(f"\n{linha}\n{', '.join(nomes)}\n{linha}\n\n{texto}\n")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(sys.argv[1])
