// Os filtros do realce, um por função. Shader Model 4.0, que toda placa com DirectX 10 ou mais nova aceita, e que o
// Windows também roda no processador.
//
// ampliar e nitidez seguem o EASU e o RCAS do FidelityFX Super Resolution 1.0.
// Copyright (c) 2021 Advanced Micro Devices, Inc. All rights reserved.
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

cbuffer Dados : register(b0) {
    // Parte usada da textura de entrada, em pontos dela: canto e tamanho.
    float4 parte;
    // Lugar no destino, em pixels: canto e tamanho.
    float4 lugar;
    // Tamanho da textura de entrada, e o de um ponto dela.
    float4 medida;
    float4 a;
    float4 b;
};

Texture2D entrada : register(t0);
Texture2D segunda : register(t1);
SamplerState liso : register(s0);

float4 tela(uint i : SV_VertexID) : SV_Position {
    return float4(i == 1 ? 3.0 : -1.0, i == 2 ? -3.0 : 1.0, 0.0, 1.0);
}

float luz(float3 c) {
    return dot(c, float3(0.2126, 0.7152, 0.0722));
}

float3 ler(int2 p) {
    return entrada.Load(int3(clamp(p, int2(0, 0), int2(medida.xy) - 1), 0)).rgb;
}

// Ponto da entrada, com fração, que cai no meio deste pixel.
float2 origem(float2 pos) {
    return parte.xy + (pos - lugar.xy) / lugar.zw * parte.zw;
}

// Y e UV separados para RGB. a: preto, ganho da luz, ganho da cor. b: pesos da matriz.
float4 converter(float4 pos : SV_Position) : SV_Target {
    float2 uv = origem(pos.xy) * medida.zw;
    float y = (entrada.Sample(liso, uv).r - a.x) * a.y;
    float2 c = (segunda.Sample(liso, uv).rg - 128.0 / 255.0) * a.z;
    return float4(saturate(float3(y + b.x * c.y, y - b.y * c.x - b.z * c.y, y + b.w * c.x)), 1.0);
}

// Tira o chuvisco: onde nada se move, mistura com os quadros anteriores (`segunda`); onde se move, só alisa um pouco
// entre vizinhos parecidos, para não deixar rastro.
// a: peso do passado; diferença que ainda é chuvisco e a que já é movimento; quanto alisar.
float4 limpar(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy);
    float3 c = ler(p);
    float3 novo = 0.0, velho = 0.0, liso3 = 0.0;
    float peso = 0.0;
    [unroll] for (int y = -1; y <= 1; y++) {
        [unroll] for (int x = -1; x <= 1; x++) {
            int2 q = clamp(p + int2(x, y), int2(0, 0), int2(medida.xy) - 1);
            float3 v = entrada.Load(int3(q, 0)).rgb;
            novo += v;
            velho += segunda.Load(int3(q, 0)).rgb;
            float3 d = abs(v - c);
            float w = saturate(1.0 - max(d.r, max(d.g, d.b)) / (a.z * 2.0));
            liso3 += v * w;
            peso += w;
        }
    }
    float3 d = abs(novo - velho) / 9.0;
    float parado = 1.0 - smoothstep(a.y, a.z, max(d.r, max(d.g, d.b)));
    float3 agora = lerp(c, liso3 / peso, a.w);
    float3 passado = segunda.Load(int3(p, 0)).rgb;
    return float4(lerp(agora, passado, a.x * parado), 1.0);
}

// Uma cópia pequena e borrada da luz, para saber o que está em área escura.
float4 iluminar(float4 pos : SV_Position) : SV_Target {
    float2 centro = origem(pos.xy);
    float2 passo = parte.zw / lugar.zw / 4.0;
    float s = 0.0;
    [unroll] for (int y = 0; y < 4; y++) {
        [unroll] for (int x = 0; x < 4; x++) {
            s += luz(entrada.SampleLevel(liso, (centro + (float2(x, y) - 1.5) * passo) * medida.zw, 0).rgb);
        }
    }
    return s / 16.0;
}

// a.xy: direção.
float4 borrar(float4 pos : SV_Position) : SV_Target {
    float2 uv = pos.xy * medida.zw;
    float s = 0.0, t = 0.0;
    [unroll] for (int i = -5; i <= 5; i++) {
        float w = exp(-i * i / 12.0);
        s += w * entrada.SampleLevel(liso, uv + a.xy * i * medida.zw, 0).r;
        t += w;
    }
    return s / t;
}

// Clareia o que está em área escura e deixa o resto como veio. b.x: quanto, de 0 a 1. `uv` é na imagem inteira.
float3 clarear(float3 c, float2 uv) {
    if (b.x <= 0.0) {
        return c;
    }
    float area = max(segunda.SampleLevel(liso, uv, 0).r, 0.02);
    float ganho = min(pow(area, 1.0 - 0.45 * b.x) / area, 1.0 + 1.6 * b.x);
    ganho = lerp(ganho, 1.0, smoothstep(0.2, 0.8, luz(c)));
    return saturate(c * ganho);
}

// Do pixel para a imagem inteira, de 0 a 1. b.yzw: canto x, largura x, canto y; a.w: altura.
float2 na_luz(float2 pos) {
    float2 t = (pos - lugar.xy) / lugar.zw;
    return float2(b.y + t.x * b.z, b.w + t.y * a.w);
}

// EASU: amplia seguindo a direção das bordas.
void toque(inout float3 soma, inout float peso, float2 d, float2 dir, float2 len, float lobo, float corte, float3 c) {
    float2 v = float2(dot(d, dir), dot(d, float2(-dir.y, dir.x))) * len;
    float d2 = min(dot(v, v), corte);
    float wb = 0.4 * d2 - 1.0;
    float wa = lobo * d2 - 1.0;
    wb *= wb;
    wa *= wa;
    wb = 1.5625 * wb - 0.5625;
    soma += c * wb * wa;
    peso += wb * wa;
}

void rumo(inout float2 dir, inout float len, float w, float cima, float esq, float meio, float dirr, float baixo) {
    float2 d = float2(dirr - esq, baixo - cima);
    float2 maior = max(abs(float2(dirr - meio, baixo - meio)), abs(float2(meio - esq, meio - cima)));
    float2 l = saturate(abs(d) / max(maior, 1e-5));
    dir += d * w;
    len += dot(l * l, float2(w, w));
}

float claro(float3 c) {
    return c.g + 0.5 * (c.r + c.b);
}

float4 ampliar(float4 pos : SV_Position) : SV_Target {
    float2 onde = origem(pos.xy);
    float2 pp = onde - 0.5;
    int2 f0 = int2(floor(pp));
    pp -= floor(pp);
    float3 cb = ler(f0 + int2(0, -1)), cc = ler(f0 + int2(1, -1));
    float3 ce = ler(f0 + int2(-1, 0)), cf = ler(f0), cg = ler(f0 + int2(1, 0)), ch = ler(f0 + int2(2, 0));
    float3 ci = ler(f0 + int2(-1, 1)), cj = ler(f0 + int2(0, 1)), ck = ler(f0 + int2(1, 1)), cl = ler(f0 + int2(2, 1));
    float3 cn = ler(f0 + int2(0, 2)), co = ler(f0 + int2(1, 2));
    float2 dir = 0.0;
    float len = 0.0;
    rumo(dir, len, (1 - pp.x) * (1 - pp.y), claro(cb), claro(ce), claro(cf), claro(cg), claro(cj));
    rumo(dir, len, pp.x * (1 - pp.y), claro(cc), claro(cf), claro(cg), claro(ch), claro(ck));
    rumo(dir, len, (1 - pp.x) * pp.y, claro(cf), claro(ci), claro(cj), claro(ck), claro(cn));
    rumo(dir, len, pp.x * pp.y, claro(cg), claro(cj), claro(ck), claro(cl), claro(co));
    float r = dot(dir, dir);
    dir = r < 1.0 / 32768.0 ? float2(1.0, 0.0) : dir * rsqrt(max(r, 1e-9));
    len = len * 0.5;
    len *= len;
    float estica = dot(dir, dir) / max(abs(dir.x), abs(dir.y));
    float2 len2 = float2(1.0 + (estica - 1.0) * len, 1.0 - 0.5 * len);
    float lobo = 0.5 - 0.29 * len;
    float corte = 1.0 / lobo;
    float3 soma = 0.0;
    float peso = 0.0;
    toque(soma, peso, float2(0, -1) - pp, dir, len2, lobo, corte, cb);
    toque(soma, peso, float2(1, -1) - pp, dir, len2, lobo, corte, cc);
    toque(soma, peso, float2(-1, 1) - pp, dir, len2, lobo, corte, ci);
    toque(soma, peso, float2(0, 1) - pp, dir, len2, lobo, corte, cj);
    toque(soma, peso, float2(0, 0) - pp, dir, len2, lobo, corte, cf);
    toque(soma, peso, float2(-1, 0) - pp, dir, len2, lobo, corte, ce);
    toque(soma, peso, float2(1, 1) - pp, dir, len2, lobo, corte, ck);
    toque(soma, peso, float2(2, 1) - pp, dir, len2, lobo, corte, cl);
    toque(soma, peso, float2(2, 0) - pp, dir, len2, lobo, corte, ch);
    toque(soma, peso, float2(1, 0) - pp, dir, len2, lobo, corte, cg);
    toque(soma, peso, float2(1, 2) - pp, dir, len2, lobo, corte, co);
    toque(soma, peso, float2(0, 2) - pp, dir, len2, lobo, corte, cn);
    float3 menor = min(min(cf, cg), min(cj, ck)), maior = max(max(cf, cg), max(cj, ck));
    return float4(clarear(clamp(soma / peso, menor, maior), na_luz(pos.xy)), 1.0);
}

float cubica(float x) {
    x = abs(x);
    return x < 1.0 ? (1.5 * x - 2.5) * x * x + 1.0 : x < 2.0 ? ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0 : 0.0;
}

// Reduz em um dos lados, contando todos os pontos que caem no pixel. a.xy: direção; a.z: pontos por pixel.
float3 reduzir(float4 pos) {
    float2 onde = origem(pos.xy);
    float centro = dot(onde, a.xy);
    float escala = clamp(a.z, 1.0, 6.0);
    int primeiro = int(floor(centro - 2.0 * escala));
    int2 outro = int2(onde * a.yx);
    float3 soma = 0.0;
    float peso = 0.0;
    [loop] for (int i = 0; i <= int(4.0 * escala) + 1; i++) {
        int q = primeiro + i;
        float w = cubica((q + 0.5 - centro) / escala);
        soma += w * ler(int2(a.xy) * q + outro);
        peso += w;
    }
    return saturate(soma / peso);
}

float4 reduzir_deitado(float4 pos : SV_Position) : SV_Target {
    return float4(reduzir(pos), 1.0);
}

// O segundo lado já sai clareado.
float4 reduzir_em_pe(float4 pos : SV_Position) : SV_Target {
    return float4(clarear(reduzir(pos), na_luz(pos.xy)), 1.0);
}

// RCAS: nitidez que não passa do claro nem do escuro dos vizinhos. a.x: quanto, de 0 a 1.
float4 nitidez(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy - lugar.xy);
    float3 e = ler(p);
    float3 cb = ler(p + int2(0, -1)), cd = ler(p + int2(-1, 0)), cf = ler(p + int2(1, 0)), ch = ler(p + int2(0, 1));
    float3 menor = min(min(cb, cd), min(cf, ch)), maior = max(max(cb, cd), max(cf, ch));
    float3 bate_embaixo = min(menor, e) / max(4.0 * maior, 1e-5);
    float3 bate_em_cima = (1.0 - max(maior, e)) / min(4.0 * menor - 4.0, -1e-5);
    float3 l = max(-bate_embaixo, bate_em_cima);
    float lobo = max(-0.1875, min(max(l.r, max(l.g, l.b)), 0.0)) * a.x;
    // Um ponto sozinho é chuvisco, e não ganha nitidez.
    float vb = claro(cb), vd = claro(cd), ve = claro(e), vf = claro(cf), vh = claro(ch);
    float faixa = max(max(max(vb, vd), max(vf, vh)), ve) - min(min(min(vb, vd), min(vf, vh)), ve);
    lobo *= 1.0 - 0.5 * saturate(abs(0.25 * (vb + vd + vf + vh) - ve) / max(faixa, 1e-5));
    float3 c = (lobo * (cb + cd + cf + ch) + e) / (4.0 * lobo + 1.0);
    // Um grão menor que um tom, para o céu e as sombras não ficarem em degraus.
    float grao = frac(52.9829189 * frac(dot(pos.xy, float2(0.06711056, 0.00583715)))) - 0.5;
    return float4(saturate(c + (a.x > 0.0 ? grao / 255.0 : 0.0)), 1.0);
}
