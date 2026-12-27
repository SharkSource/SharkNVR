// Os filtros do nível Máximo, que se somam aos do realce.
//
// A rede que amplia é a ArtCNN C4F16, com os pesos em maximo.bin, na ordem do arquivo original.
// Copyright (c) 2024 João Chrisóstomo
// Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
// documentation files (the "Software"), to deal in the Software without restriction, including without limitation the
// rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
// persons to whom the Software is furnished to do so, subject to the following conditions:
// The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
// Software.
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
// WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
// COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
// OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

// A rede: 16 canais em quatro texturas, e convoluções de 3 × 3. Ela só vê a luz; as cores são ampliadas à parte.

// Para cada quatro saídas e cada vizinho, os pesos das 16 entradas; no fim, o que se soma a cada saída.
cbuffer Pesos : register(b1) {
    min16float4 pesos[580];
};

Texture2D<min16float4> canais[4] : register(t0);
// O que saiu da primeira camada.
Texture2D<min16float4> primeira[4] : register(t4);

struct Dezesseis {
    min16float4 v[4] : SV_Target;
};

// a.xy: onde, na imagem, começa o pedaço que vai ser ampliado.
Dezesseis rede_entrar(float4 pos : SV_Position) {
    int2 p = int2(pos.xy) + int2(a.xy);
    Dezesseis r;
    [unroll] for (int o = 0; o < 4; o++) {
        r.v[o] = pesos[36 + o];
    }
    [unroll] for (int t = 0; t < 9; t++) {
        min16float v = (min16float)luz(ler(p + int2(t % 3 - 1, t / 3 - 1)));
        [unroll] for (int s = 0; s < 4; s++) {
            r.v[s] += pesos[s * 9 + t] * v;
        }
    }
    return r;
}

min16float4x4 canais_em(int2 p) {
    int3 q = int3(clamp(p, int2(0, 0), int2(medida.xy) - 1), 0);
    return min16float4x4(canais[0].Load(q), canais[1].Load(q), canais[2].Load(q), canais[3].Load(q));
}

min16float4 somar(min16float4x4 m, int k) {
    min16float4 r = 0.0;
    [unroll] for (int i = 0; i < 4; i++) {
        int j = (k + i) * 4;
        r += mul(m[i], min16float4x4(pesos[j], pesos[j + 1], pesos[j + 2], pesos[j + 3]));
    }
    return r;
}

Dezesseis camada(int2 p) {
    Dezesseis r;
    [unroll] for (int o = 0; o < 4; o++) {
        r.v[o] = pesos[576 + o];
    }
    [unroll] for (int t = 0; t < 9; t++) {
        min16float4x4 m = canais_em(p + int2(t % 3 - 1, t / 3 - 1));
        [unroll] for (int s = 0; s < 4; s++) {
            r.v[s] += somar(m, s * 36 + t * 4);
        }
    }
    return r;
}

Dezesseis rede_meio(float4 pos : SV_Position) {
    Dezesseis r = camada(int2(pos.xy));
    [unroll] for (int o = 0; o < 4; o++) {
        r.v[o] = max(r.v[o], 0.0);
    }
    return r;
}

Dezesseis rede_somar(float4 pos : SV_Position) {
    int2 p = int2(pos.xy);
    Dezesseis r = camada(p);
    [unroll] for (int o = 0; o < 4; o++) {
        r.v[o] += primeira[o].Load(int3(p, 0));
    }
    return r;
}

// Os quatro pontos que saem de cada um.
float4 rede_sair(float4 pos : SV_Position) : SV_Target {
    min16float4 r = pesos[144];
    [unroll] for (int t = 0; t < 9; t++) {
        r += somar(canais_em(int2(pos.xy) + int2(t % 3 - 1, t / 3 - 1)), t * 4);
    }
    return saturate(r);
}

// Põe a luz da rede (`segunda`) nas cores da imagem. a.xy: o começo do pedaço.
float4 rede_juntar(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy);
    float4 q = segunda.Load(int3(p / 2, 0));
    float2 y2 = (p.x & 1) ? q.yw : q.xz;
    float y = (p.y & 1) ? y2.y : y2.x;
    float3 c = entrada.SampleLevel(liso, (a.xy + pos.xy * 0.5) * medida.zw, 0).rgb;
    return float4(saturate(c + y - luz(c)), 1.0);
}

// A busca do movimento: de onde veio cada bloco, do quadro anterior (`segunda`) para este. Os vetores são em pontos da
// imagem e apontam para o passado.

Texture2D vetores : register(t2);

float4 cinza(float4 pos : SV_Position) : SV_Target {
    return luz(ler(int2(pos.xy)));
}

float4 encolher(float4 pos : SV_Position) : SV_Target {
    float2 centro = origem(pos.xy);
    float2 passo = parte.zw / lugar.zw / 4.0;
    float s = 0.0;
    [unroll] for (int i = 0; i < 4; i++) {
        s += entrada.SampleLevel(liso, (centro + (float2(i % 2, i / 2) * 2.0 - 1.0) * passo) * medida.zw, 0).r;
    }
    return s / 4.0;
}

// Diferença entre um ponto e o que estava a `v` dali.
float erro_em(int2 q, int2 v, int2 fim) {
    float d = entrada.Load(int3(clamp(q, int2(0, 0), fim), 0)).r
        - segunda.Load(int3(clamp(q + v, int2(0, 0), fim), 0)).r;
    return d * d;
}

// A média das diferenças em 4 × 4 pontos a partir de `p`. Laços de tamanho fixo e sem dividir: a placa sofre com o resto.
float erro4(int2 p, int2 v) {
    int2 fim = int2(medida.xy) - 1;
    float s = 0.0;
    [unroll] for (int y = 0; y < 4; y++) {
        [unroll] for (int x = 0; x < 4; x++) {
            s += erro_em(p + int2(x, y), v, fim);
        }
    }
    return s / 16.0;
}

// Em 8 × 8 pontos, de `passo` em `passo`.
float erro8(int2 p, int2 v, int passo) {
    int2 fim = int2(medida.xy) - 1;
    float s = 0.0;
    [loop] for (int y = 0; y < 8; y++) {
        [unroll] for (int x = 0; x < 8; x++) {
            s += erro_em(p + int2(x, y) * passo, v, fim);
        }
    }
    return s / 64.0;
}

// Na imagem oito vezes menor, para blocos de 16 pontos: até 48 pontos por quadro para cada lado.
float4 mover_longe(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy) * 2 - 1;
    int2 melhor = 0;
    // Parado, a não ser que mover seja claramente melhor.
    float menor = erro4(p, melhor) * 0.9 - 2e-6;
    [loop] for (int y = -6; y <= 6; y++) {
        [loop] for (int x = -6; x <= 6; x++) {
            float e = erro4(p, int2(x, y));
            if (e < menor) {
                menor = e;
                melhor = int2(x, y);
            }
        }
    }
    return float4(melhor * 8.0, 0.0, 0.0);
}

// Para blocos de 8 pontos, parte dos vetores da escala anterior e acerta em volta. a.x: pontos da imagem em cada um
// daqui; a.y: até onde procurar; a.z: blocos daqui em cada um da anterior; a.w: pular pontos.
float4 mover_perto(float4 pos : SV_Position) : SV_Target {
    int bloco = int(8.0 / a.x);
    int passo = int(a.w);
    int2 p = int2(pos.xy) * bloco - bloco / 2;
    int2 dono = int2(pos.xy / a.z);
    int2 ultimo = int2(b.xy) - 1;
    static const int2 VOLTA[5] = {int2(0, 0), int2(-1, 0), int2(1, 0), int2(0, -1), int2(0, 1)};
    int2 melhor = 0;
    float menor = erro8(p, melhor, passo) * 0.95 - 1e-6;
    [loop] for (int i = 0; i < 5; i++) {
        int2 v = int2(round(vetores.Load(int3(clamp(dono + VOLTA[i], int2(0, 0), ultimo), 0)).xy / a.x));
        float e = erro8(p, v, passo);
        if (e < menor) {
            menor = e;
            melhor = v;
        }
    }
    int alcance = int(a.y);
    int2 meio = melhor;
    if (any(meio != 0) || alcance > 1) {
        [loop] for (int y = -alcance; y <= alcance; y++) {
            [loop] for (int x = -alcance; x <= alcance; x++) {
                float e = erro8(p, meio + int2(x, y), passo);
                if (e < menor) {
                    menor = e;
                    melhor = meio + int2(x, y);
                }
            }
        }
    }
    float2 fino = melhor;
    // Na última escala, a fração do ponto: o fundo da curva que passa pelos vizinhos.
    if (a.x == 1.0 && any(melhor != 0)) {
        float c = erro8(p, melhor, passo);
        float l = erro8(p, melhor + int2(-1, 0), passo), r = erro8(p, melhor + int2(1, 0), passo);
        float u = erro8(p, melhor + int2(0, -1), passo), d = erro8(p, melhor + int2(0, 1), passo);
        float2 curva = float2(l + r, u + d) - 2.0 * c;
        fino += clamp(0.5 * float2(l - r, u - d) / max(curva, 1e-7), -0.5, 0.5) * (curva > 1e-7 ? 1.0 : 0.0);
    }
    return float4(fino * a.x, 0.0, 0.0);
}

// O passado em um ponto com fração, sem borrar como a média simples.
float3 passado_em(float2 pos) {
    float2 c = floor(pos - 0.5) + 0.5;
    float2 f = pos - c;
    float2 w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    float2 w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    float2 w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    float2 w3 = f * f * (-0.5 + 0.5 * f);
    float2 w12 = w1 + w2;
    float2 x0 = (c - 1.0) * medida.zw, x12 = (c + w2 / w12) * medida.zw, x3 = (c + 2.0) * medida.zw;
    float4 s = float4(segunda.SampleLevel(liso, float2(x12.x, x0.y), 0).rgb, 1.0) * (w12.x * w0.y);
    s += float4(segunda.SampleLevel(liso, float2(x0.x, x12.y), 0).rgb, 1.0) * (w0.x * w12.y);
    s += float4(segunda.SampleLevel(liso, float2(x12.x, x12.y), 0).rgb, 1.0) * (w12.x * w12.y);
    s += float4(segunda.SampleLevel(liso, float2(x3.x, x12.y), 0).rgb, 1.0) * (w3.x * w12.y);
    s += float4(segunda.SampleLevel(liso, float2(x12.x, x3.y), 0).rgb, 1.0) * (w12.x * w3.y);
    return saturate(s.rgb / s.a);
}

float maior_de(float3 c) {
    return max(c.r, max(c.g, c.b));
}

// Como `limpar`, mas segue o que se move. Os números em `a` são os mesmos.
float4 limpar_movendo(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy);
    float3 perto[9];
    float3 c = ler(p), novo = 0.0, liso3 = 0.0;
    float peso = 0.0;
    int i;
    [unroll] for (i = 0; i < 9; i++) {
        float3 v = ler(p + int2(i % 3 - 1, i / 3 - 1));
        perto[i] = v;
        novo += v;
        float w = saturate(1.0 - maior_de(abs(v - c)) / (a.z * 2.0));
        liso3 += v * w;
        peso += w;
    }
    // Os vetores dos quatro blocos mais próximos, ou nenhum: na beira de um carro, uns são dele e outros, da rua.
    int2 canto = int2(floor(pos.xy / 8.0 - 0.5));
    int2 ultimo = int2(b.xy) - 1;
    float2 melhor = 0.0;
    float menor = 1e9, media = 0.0;
    [loop] for (int k = 0; k < 5; k++) {
        float2 v = 0.0;
        if (k > 0) {
            v = vetores.Load(int3(clamp(canto + int2(k % 2, k / 3), int2(0, 0), ultimo), 0)).xy;
        }
        if (k == 0 || any(v != 0.0)) {
            float3 velho = 0.0;
            float soma = 0.0;
            [loop] for (int j = 0; j < 9; j++) {
                float3 u = segunda.SampleLevel(liso, (pos.xy + v + float2(j % 3 - 1, j / 3 - 1)) * medida.zw, 0).rgb;
                velho += u;
                soma += maior_de(abs(perto[j] - u));
            }
            soma /= 9.0;
            float e = k == 0 ? soma * 0.9 - 0.001 : soma;
            if (e < menor) {
                menor = e;
                melhor = v;
                // A diferença entre as médias não vê o chuvisco; a de ponto a ponto vê também a textura.
                media = max(maior_de(abs(novo - velho)) / 9.0, soma * 0.6);
            }
        }
    }
    float igual = 1.0 - smoothstep(a.y, a.z, media);
    float3 agora = lerp(c, liso3 / peso, a.w);
    float3 passado = any(melhor != 0.0) ? passado_em(pos.xy + melhor) : segunda.Load(int3(p, 0)).rgb;
    return float4(lerp(agora, passado, a.x * igual), 1.0);
}
