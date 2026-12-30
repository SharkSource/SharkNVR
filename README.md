<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/sharknvr-nome-escuro.svg">
    <img src="assets/sharknvr-nome.svg" width="428" alt="SharkNVR">
  </picture>
</h1>

App para Windows que mostra, move e grava câmeras de segurança, uma ou várias lado a lado. Feito em Rust, com WinUI 3 e
Fluent Design. Fala com a câmera direto, na sua rede: **sem nuvem**. A internet só é usada para o app se atualizar.

**[Baixar a versão mais recente](https://github.com/SharkSource/SharkNVR/releases/latest)**

## Instalar

- **`sharknvr-…-instalador.exe`** (recomendado): instala só para o seu usuário, sem administrador. Para remover, use
  *Aplicativos instalados*, nas Configurações do Windows.
- **`sharknvr-…-x64.zip`**: sem instalação. Extraia tudo em uma pasta e abra o `SharkNVR.exe`.

Feito para o Windows 11 de 64 bits. No Windows 10 (1809 ou mais novo) deve abrir, mas não foi testado. O programa não
tem assinatura digital, então o Windows pode exibir um aviso na primeira vez. As somas SHA-256 acompanham cada versão.

O app se atualiza sozinho: procura a versão nova no GitHub uma vez por dia, confere a soma do que baixou e instala
quando está fechado. Dá para desligar em *Ajustes*. A cópia do zip não se atualiza sozinha; lá, o botão *Procurar
atualização* abre a página de download.

## O que faz

- Imagem ao vivo em 2K ou leve, com som, tela cheia e foto. O som sai pela saída padrão do Windows ou por outra, à
  sua escolha em *Ajustes*.
- Movimento pelos botões ou pelas setas do teclado, e posições salvas, com o nome que você quiser.
- Zoom de até 8 vezes com a roda do mouse, no ponto em que ela está. É na tela: a foto e a gravação saem inteiras.
- Realce da imagem: tira o chuvisco, clareia as sombras e dá nitidez, também no zoom. É só na tela, e diminui sozinho
  se o computador não acompanhar. O nível Máximo, para placas de vídeo fortes, amplia o zoom com uma rede neural
  ([ArtCNN](https://github.com/Artoriuz/ArtCNN), licença MIT) e limpa também o que se move.
- Várias câmeras em grade: o clique escolhe uma, o clique duplo mostra só ela. O painel, o som, a foto e a gravação
  valem para a escolhida; a gravação por movimento vale para todas.
- Gravação quando você mandar e, se quiser, quando houver movimento.
- Gravações por dia, com uma régua de 24 horas: cada marca é um movimento, uma gravação ou uma foto, e o clique nela
  acha o arquivo na lista.
- Brilho, contraste, cor, nitidez e taxa de vídeo da câmera, conforme o que ela oferecer.

## Conectar

1. No app do fabricante, crie um usuário e uma senha para a câmera. A opção costuma ficar nas configurações avançadas,
   com um nome como Conta da câmera.
2. No SharkNVR, escolha a câmera encontrada na rede e digite esse usuário e essa senha.

Para pôr mais uma, use Adicionar câmera, em Ajustes. Sem câmera por perto, *Conhecer o app com uma câmera de
demonstração* mostra tudo funcionando com um vídeo desenhado, que o próprio app faz.

A senha e as configurações ficam só no seu computador, em `%LOCALAPPDATA%\SharkNVR`, com a senha cifrada pelo Windows.
O app fala com a câmera por RTSP e ONVIF, na rede local, e as imagens não saem dela. Para se atualizar, ele pergunta ao
GitHub qual é a versão mais recente e baixa o instalador; dá para desligar em *Ajustes*.

## Limites

- Só foi testado com um modelo de câmera. Outras com RTSP e ONVIF podem funcionar em parte.
- Sem placa de vídeo, a imagem é desenhada pelo processador, e o realce costuma se desligar.
- Há câmera que diz por ONVIF que aceita outra taxa de vídeo, mas mantém a dela; o app percebe e para de oferecer.
- Visão noturna, luz, alarme e privacidade só mudam no app do fabricante.
- A gravação por movimento funciona com o SharkNVR aberto.
- Várias senhas erradas seguidas bloqueiam a câmera por um tempo. O app nunca repete sozinho uma senha recusada.

## Teclas

| Tecla | Faz |
| --- | --- |
| Setas | Movem a câmera enquanto apertadas |
| F ou F11 | Tela cheia; Esc sai |
| G | Todas lado a lado, ou só a escolhida |
| 1 a 9 | Escolhem a câmera |
| M | Liga ou tira o som |
| Ctrl+S | Foto |
| Ctrl+R | Começa ou para a gravação |

## Compilar

Com o [Rust](https://rustup.rs) e as ferramentas de C++ do Visual Studio:

```powershell
cargo run --release            # exige o Windows App Runtime instalado
cargo test
cargo run --example simulada   # câmeras de mentira em 127.0.0.1:12020:10554 e 127.0.0.1:12021:10555
./ferramentas/empacotar.ps1    # zip e instalador em target\pacotes
```

`SHARKNVR_DADOS` aponta para outra pasta de dados, para testar sem mexer na sua configuração. Com
`SHARKNVR_SEM_PLACA=1`, o app se comporta como em um computador sem placa de vídeo. Uma tag `vX.Y.Z` igual à versão do
`Cargo.toml` gera e publica a versão.

## Licença

[PolyForm Noncommercial 1.0.0](LICENSE.md): uso, cópia e mudanças livres para fins não comerciais. As bibliotecas usadas
têm as próprias licenças, que acompanham cada versão. O realce usa o FidelityFX Super Resolution 1.0, da AMD, e a rede
ArtCNN, de João Chrisóstomo, ambos sob a licença MIT.

O SharkNVR não tem vínculo com fabricantes de câmeras.
