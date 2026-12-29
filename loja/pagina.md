# SharkNVR na Microsoft Store

O texto da página do app, para copiar no Partner Center (produto `9NVQ4X2G2BFP`).

- **Categoria:** Segurança
- **Preço:** grátis, sem compras no app
- **Política de privacidade:** https://www.sharkapps.workers.dev/privacidade
- **Site:** https://www.sharkapps.workers.dev/sharknvr
- **Suporte:** https://github.com/SharkSource/SharkNVR/issues
- **Palavras-chave:** câmera de segurança, nvr, onvif, rtsp, vigilância, gravar câmera, câmera ip

## Descrição curta

Mostra, move e grava as câmeras de segurança da sua rede, uma ou várias lado a lado, sem passar pela nuvem.

## Descrição

De olho em casa, sem sair da sua rede.

O SharkNVR fala direto com as suas câmeras: mostra a imagem ao vivo, move, aproxima e grava, uma câmera ou várias em grade. Pode gravar só quando houver movimento e organiza as gravações por dia, em uma régua de 24 horas.

Precisa de câmeras com RTSP e ONVIF, e cada modelo oferece uma parte dos recursos. Ainda não tem câmera? Uma câmera de demonstração, feita pelo próprio app, mostra como tudo funciona. A senha fica cifrada pelo Windows, e as imagens não saem da sua rede.

## Recursos

- Uma câmera ou várias em grade, ao vivo
- Move a câmera e guarda posições
- Zoom de até 8 vezes no ponto do mouse
- Grava quando você manda ou quando há movimento
- Gravações por dia, em uma régua de 24 horas
- Clareia sombras e tira o chuvisco da imagem
- Câmera de demonstração para conhecer o app

## Por que runFullTrust

O app é um programa de desktop Win32 com interface WinUI 3. Precisa de runFullTrust para falar com as câmeras na rede local, usar a placa de vídeo para mostrar a imagem e gravar na pasta que o usuário escolher.

## Notas para a certificação

Não é preciso ter uma câmera para testar.

1. Abra o app. Na tela Conectar uma câmera, clique em Conhecer o app com uma câmera de demonstração, no fim da página.
2. O vídeo ao vivo começa em poucos segundos. É um desenho feito pelo próprio app, em que um carro passa a cada 20 segundos.
3. Tire uma foto e grave pelos botões de baixo; os arquivos aparecem em Gravações.
4. Os botões de mover e as posições são aceitos pela câmera de demonstração, mas o vídeo dela não muda de ângulo.
5. O app usa a rede local para achar câmeras, e o Windows pode pedir permissão no firewall. Pode recusar: a demonstração não depende disso.
