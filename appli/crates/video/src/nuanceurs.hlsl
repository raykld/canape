// Tout ce qui est dessiné sur la carte : copie de l'écran, curseur, réduction + NV12, aperçu et mire.
Texture2D<float4> src : register(t0);
SamplerState lisse : register(s0);
cbuffer C : register(b0) { float4 A; float4 B; };

float4 plein(uint i : SV_VertexID) : SV_Position { return float4(i == 1 ? 3 : -1, i == 2 ? -3 : 1, 0, 1); }

// ------------------------------------------------------------ réduction : bicubique (Catmull-Rom) à la bonne échelle
float noyau(float x) {
    x = abs(x);
    return x < 1 ? (1.5 * x - 2.5) * x * x + 1 : x < 2 ? ((2.5 - 0.5 * x) * x - 4) * x + 2 : 0;
}
// D'abord en largeur, puis en hauteur : deux passes, donc une poignée de lectures par pixel. A = taille source, taille image.
float4 largeur(float4 pos : SV_Position) : SV_Target {
    float r = max(A.x / A.z, 1), p = pos.x * A.x / A.z, sp = 0;
    float3 s = 0;
    [loop] for (int x = int(ceil(p - 2 * r - 0.5)); x <= int(floor(p + 2 * r - 0.5)); x++) {
        float k = noyau((x + 0.5 - p) / r);
        s += k * src.Load(int3(clamp(x, 0, int(A.x) - 1), pos.y, 0)).rgb;
        sp += k;
    }
    return float4(saturate(s / sp), 1);
}
float4 hauteur(float4 pos : SV_Position) : SV_Target {
    float r = max(A.y / A.w, 1), p = pos.y * A.y / A.w, sp = 0;
    float3 s = 0;
    [loop] for (int y = int(ceil(p - 2 * r - 0.5)); y <= int(floor(p + 2 * r - 0.5)); y++) {
        float k = noyau((y + 0.5 - p) / r);
        s += k * src.Load(int3(pos.x, clamp(y, 0, int(A.y) - 1), 0)).rgb;
        sp += k;
    }
    return float4(saturate(s / sp), 1);
}

// Puis BT.709, plage limitée (16-235), depuis une image déjà à la bonne taille (A.xy).
static const float3 GRIS = float3(0.2126, 0.7152, 0.0722);
float4 luma(float4 pos : SV_Position) : SV_Target { return (16 + 219 * dot(src.Load(int3(pos.xy, 0)).rgb, GRIS)) / 255; }
// Un échantillon de couleur pour 4 pixels, calé à gauche comme le veut la norme.
float4 chroma(float4 pos : SV_Position) : SV_Target {
    static const int DX[5] = { -3, -1, 0, 1, 3 };
    static const float KX[5] = { -1, 9, 16, 9, -1 }, KY[4] = { -1, 9, 9, -1 };
    int2 p = int2(pos.xy) * 2, fin = int2(A.xy) - 1;
    float3 c = 0;
    for (int j = 0; j < 4; j++) for (int i = 0; i < 5; i++) c += KX[i] * KY[j] * src.Load(int3(clamp(p + int2(DX[i], j - 1), 0, fin), 0)).rgb;
    c = saturate(c / 512);
    float y = dot(c, GRIS);
    return float4((128 + 224 * float2((c.b - y) / 1.8556, (c.r - y) / 1.5748)) / 255, 0, 1);
}

// Moyenne toute simple, pour la petite image de l'hôte.
float4 apercu(float4 pos : SV_Position) : SV_Target {
    float2 r = A.xy / A.zw, d = (floor(pos.xy)) * r;
    int2 n = clamp(int2(ceil(r / 2)), 1, 8);
    float3 s = 0;
    for (int y = 0; y < n.y; y++) for (int x = 0; x < n.x; x++) s += src.SampleLevel(lisse, (d + (float2(x, y) + 0.5) * r / n) / A.xy, 0).rgb;
    return float4(s / (n.x * n.y), 1);
}

// ------------------------------------------------------------ écran tourné ou en HDR -> image normale
// A.xy = taille à l'endroit, B.x = quarts de tour, B.y = 1 si HDR (scRGB), B.z = blanc du bureau en nits
float4 redresse(float4 pos : SV_Position) : SV_Target {
    int2 p = int2(pos.xy), t = int2(A.xy);
    int q = int(B.x);
    p = q == 1 ? int2(p.y, t.x - 1 - p.x) : q == 2 ? t - 1 - p : q == 3 ? int2(t.y - 1 - p.y, p.x) : p;
    float3 c = src.Load(int3(p, 0)).rgb;
    if (B.y > 0) {
        c = max(c * 80 / B.z, 0);
        float m = max(c.r, max(c.g, c.b));
        if (m > 0.8) c *= (0.8 + 0.2 * (1 - exp((0.8 - m) / 0.6))) / m; // les très hautes lumières sont tassées, pas coupées
        c = c <= 0.0031308 ? c * 12.92 : 1.055 * pow(abs(c), 1 / 2.4) - 0.055;
    }
    return float4(c, 1);
}

// ------------------------------------------------------------ curseur : dessiné sans mise à l'échelle dans son rectangle
float4 curseur(float4 pos : SV_Position) : SV_Target { return src.Load(int3(int2(floor(pos.xy)) - int2(A.xy), 0)); }

// ------------------------------------------------------------ mire : une fausse partie de jeu, l'image n° n est toujours la même
uint melange(uint2 p) {
    p = p * 1664525u + 1013904223u;
    p.x += p.y * 1664525u; p.y += p.x * 1664525u; p ^= p >> 16;
    p.x += p.y * 1664525u; p.y += p.x * 1664525u; p ^= p >> 16;
    return p.x;
}
float alea(int2 p) { return (melange(uint2(p)) & 0xffff) / 65535.0; }
float bruit(float2 p) {
    float2 e = floor(p), f = p - e;
    int2 i = int2(e);
    f = f * f * (3 - 2 * f);
    return lerp(lerp(alea(i), alea(i + int2(1, 0)), f.x), lerp(alea(i + int2(0, 1)), alea(i + int2(1, 1)), f.x), f.y);
}
// pix = taille d'un pixel dans l'espace de p : les détails trop fins s'effacent, comme avec des mipmaps
float relief(float2 p, float pix) {
    float s = 0, a = 0.5;
    for (int i = 0; i < 6; i++) {
        s += a * lerp(0.5, bruit(p), saturate(1.6 - 2 * pix));
        p = p * 2.03 + 17.3; pix *= 2.03; a *= 0.58;
    }
    return s;
}
float dedans(float d, float e) { return saturate(0.5 - d / e); } // bord net, lissé sur un pixel

static const uint2 POLICE[] = { uint2(0x8b268be, 0x3e), uint2(0x81fe100, 0x0), uint2(0x93470c2, 0x46), uint2(0x97160a1, 0x31), uint2(0xfe48a18, 0x10), uint2(0x8b162a7, 0x39), uint2(0x932653c, 0x30), uint2(0xa27881, 0x3), uint2(0x93264b6, 0x36), uint2(0x5326486, 0x1e), uint2(0x0, 0x0), uint2(0x22448fe, 0x7e), uint2(0x93264ff, 0x36), uint2(0x83060be, 0x22), uint2(0x45060ff, 0x1c), uint2(0x93264ff, 0x41), uint2(0x2244ff, 0x1), uint2(0xa3060be, 0x32), uint2(0x102047f, 0x7f), uint2(0x83fe080, 0x0), uint2(0x7f06020, 0x1), uint2(0x445047f, 0x41), uint2(0x810207f, 0x40), uint2(0x41017f, 0x7f), uint2(0x202027f, 0x7f), uint2(0x83060be, 0x3e), uint2(0x12244ff, 0x6), uint2(0x43460be, 0x5e), uint2(0x52644ff, 0x46), uint2(0x93264c6, 0x31), uint2(0x3fc081, 0x1), uint2(0x810203f, 0x3f), uint2(0x410101f, 0x1f), uint2(0x406107f, 0x7f), uint2(0x2820a63, 0x63), uint2(0x9e0203, 0x3), uint2(0x8b268e1, 0x43), uint2(0xd9b00, 0x0), uint2(0x183000, 0x0), uint2(0x820820, 0x2), uint2(0xc8209a3, 0x62), uint2(0x1020408, 0x8) };
static const uint TEXTE[] = {
    20, 25, 31, 15, 31, 28, 10, 1, 10, 10, 32, 19, 15, 10, 8, 7, 40, 10, 10, 11, 28, 17, 15, 24, 30, 10, 1, 2, 5, 0, 10, 10, 36, 25, 24, 15, 10, 4, 39, 9, 10, 10,
    25, 12, 20, 15, 13, 30, 19, 16, 37, 10, 28, 11, 23, 15, 24, 15, 28, 10, 22, 15, 29, 10, 27, 31, 11, 30, 28, 15, 10, 23, 11, 24, 15, 30, 30, 15, 29, 10, 11, 31, 10, 10,
    13, 11, 24, 11, 26, 15, 10, 11, 32, 11, 24, 30, 10, 22, 11, 10, 16, 19, 24, 10, 14, 31, 10, 30, 15, 23, 26, 29, 10, 19, 23, 26, 11, 28, 30, 19, 38, 10, 10, 10, 10, 10,
    19, 24, 32, 15, 24, 30, 11, 19, 28, 15, 37, 10, 13, 22, 15, 10, 34, 2, 10, 41, 10, 26, 25, 30, 19, 25, 24, 10, 34, 5, 10, 41, 10, 13, 11, 28, 30, 15, 38, 10, 10, 10 };
// encre du caractère c au point p (en points de 5x7)
float lettre(uint c, int2 p) {
    if (any(p < 0) || p.x > 4 || p.y > 6) return 0;
    uint2 g = POLICE[c];
    return p.x < 4 ? (g.x >> (p.x * 7 + p.y)) & 1 : (g.y >> p.y) & 1;
}
float ligne(float2 p, uint num, uint nb) { // les lignes toutes faites
    int2 q = int2(floor(p));
    if (any(q < 0) || q.y > 6 || q.x >= int(nb * 6)) return 0;
    return lettre(TEXTE[num * 42 + uint(q.x) / 6], int2(uint(q.x) % 6, q.y));
}
float nombre(float2 p, uint v, uint chiffres) {
    int2 q = int2(floor(p));
    if (any(q < 0) || q.y > 6 || q.x >= int(chiffres * 6)) return 0;
    for (uint i = chiffres - 1; i > uint(q.x) / 6; i--) v /= 10;
    return lettre(v % 10, int2(uint(q.x) % 6, q.y));
}
float3 briques(float2 p, float pix) {
    float rang = floor(p.y / 26);
    float2 q = float2(p.x + (uint(int(rang)) & 1) * 30, p.y), c = floor(q / float2(60, 26)), f = q - c * float2(60, 26);
    float joint = min(min(f.x, 60 - f.x), min(f.y, 26 - f.y));
    float3 b = lerp(float3(0.52, 0.2, 0.13), float3(0.74, 0.36, 0.22), alea(int2(c))) * (0.55 + 0.9 * relief(p / 14, pix / 14));
    return lerp(float3(0.62, 0.6, 0.55) * (0.7 + 0.5 * bruit(p / 3)), b, saturate((joint - 2) / pix));
}

// A.xy = taille, B.x = numéro de l'image (bits bruts)
float4 mire(float4 pos : SV_Position) : SV_Target {
    uint n = asuint(B.x);
    uint2 px = uint2(pos.xy);
    // numéro d'image : 4 lignes de 8 carrés (blanc = 1), poids forts d'abord, 24 bits puis 8 de contrôle
    uint cote = uint(A.y) / 36;
    if (px.x < 8 * cote && px.y < 4 * cote) {
        uint v = n & 0xffffff, code = v << 8 | (((v >> 16) ^ (v >> 8) ^ v ^ 0xa5) & 0xff);
        return (code >> (31 - (px.y / cote * 8 + px.x / cote))) & 1 ? 1 : float4(0, 0, 0, 1);
    }
    float e = 1440 / A.y, L = A.x * e, t = n / 60.0; // tout est exprimé en pixels de 1440p
    float2 u = pos.xy * e;
    float cam = 780 * t + 300 * sin(t * 1.1), horizon = 600 + 45 * sin(t * 0.8) + 6 * sin(t * 19);
    float3 c;
    if (u.y < horizon) { // ciel, nuages, collines
        float h = (horizon - u.y) / 600;
        c = lerp(float3(0.86, 0.75, 0.62), float3(0.16, 0.36, 0.68), saturate(h));
        c = lerp(c, 0.97, smoothstep(0.52, 0.78, relief(float2(u.x + cam * 0.08, u.y * 2.2) / 260, e / 260)) * saturate(h * 3));
        for (int i = 0; i < 3; i++) {
            float x = u.x + cam * (0.12 + 0.14 * i), crete = 60 + 210 * bruit(float2(x / (340 - 70 * i), 7 * i)) + 34 * bruit(float2(x / 38, 3 + i)) - 60 * i;
            float3 roche = lerp(float3(0.36, 0.44, 0.52), float3(0.2, 0.34, 0.16), i / 2.0) * (0.45 + 1.1 * relief(float2(x, u.y) / 48, e / 48));
            c = lerp(c, roche, dedans(horizon - crete - u.y, e));
        }
    } else { // sol en perspective, qui avance et qui glisse
        float d = u.y - horizon + 6, z = 860 / d;
        float2 m = float2((u.x - L / 2) * z + cam, z * 900 + 1500 * t);
        float pix = z * e;
        float2 dalle = floor(m / 320), f = m - dalle * 320;
        float bord = min(min(f.x, 320 - f.x), min(f.y, 320 - f.y));
        float3 herbe = lerp(float3(0.13, 0.27, 0.08), float3(0.42, 0.5, 0.18), relief(m / 40, pix / 40));
        float3 pierre = float3(0.5, 0.48, 0.46) * (0.45 + 1.1 * relief(m / 26 + 90, pix / 26)) * (0.8 + 0.4 * alea(int2(dalle)));
        c = alea(int2(dalle) + 1000) > 0.55 ? pierre * lerp(0.35, 1, saturate((bord - 5) / max(pix, 1))) : herbe;
        c = lerp(c, float3(0.86, 0.75, 0.62), saturate(z / 60));
    }
    for (int k = 0; k < 5; k++) { // colonnes en briques, à des vitesses différentes
        float v = 0.55 + 0.24 * k, l = 90 + 46 * k, tour = L + 700;
        float x = k * 733 - cam * v + 1e4 * tour;
        x = x - floor(x / tour) * tour - 350;
        float haut = 520 - 95 * k, bas = horizon + 90 + 120 * k;
        float2 q = float2(u.x - x, u.y - haut);
        float s = dedans(max(abs(q.x) - l, max(-q.y, u.y - bas)), e);
        if (s > 0) c = lerp(c, briques(q, e) * (1.1 - 0.7 * abs(q.x / l)), s);
    }
    { // roue dentée qui tourne, couleurs vives
        float2 q = u - float2(L * 0.68 + 330 * sin(t * 1.7), 470 + 150 * cos(t * 2.3));
        float r = length(q), a = atan2(q.y, q.x) + t * 2.6, dent = 128 + 22 * saturate(8 * sin(a * 9) + 0.5);
        c = lerp(c, frac(a * 0.95493) < 0.5 ? float3(0.93, 0.08, 0.1) : float3(1, 0.83, 0.05), dedans(r - dent, e));
        c = lerp(c, float3(0.06, 0.12, 0.75), dedans(r - 46, e));
        c = lerp(c, 1, dedans(abs(r - 90) - 3, e));
    }
    for (int j = 0; j < 14; j++) { // étincelles
        float vie = t * (0.7 + 0.5 * alea(int2(j, 1))) + alea(int2(j, 2)), f = frac(vie);
        int g = int(floor(vie));
        float2 o = float2(L * alea(int2(j, g + 50)), 1150 - 200 * alea(int2(j, g + 90))) + float2((alea(int2(g, j)) - 0.5) * 900 * f, -900 * f + 1100 * f * f);
        c = lerp(c, float3(1, 0.75 - 0.5 * f, 0.15), dedans(length(u - o) - 9 * (1 - f), e));
    }
    // affichage du jeu : vie, carte, textes fins (1 point = 1 pixel) et moins fins
    float2 v = u - float2(40, 1210);
    if (all(v > 0) && all(v < float2(620, 190))) {
        c = lerp(c, float3(0.03, 0.04, 0.07), 0.72);
        if (v.y > 22 && v.y < 40 && v.x > 20 && v.x < 520) c = v.x - 20 < 250 + 220 * sin(t * 0.7) ? lerp(float3(0.85, 0.1, 0.1), float3(0.2, 0.85, 0.3), v.x / 520) : 0.12;
        float2 p = floor(pos.xy) - floor(float2(60, 1210) / e);
        float encre = ligne((p - float2(0, 60 / e)) / max(1, round(2 / e)), 0, 42);
        for (int i = 1; i < 4; i++) encre = max(encre, ligne(p - float2(0, 90 / e + 12 * i), i, 42));
        encre = max(encre, nombre((p - float2(300 / e, 100 / e)) / max(2, round(6 / e)), n * 7, 6));
        c = lerp(c, 0.96, encre);
    }
    float2 w = u - float2(L - 190, 190);
    float r2 = length(w);
    if (r2 < 152) { // mini-carte
        float2 m = (u - float2(L - 190, 190)) * 9 + float2(cam, -1500 * t);
        float3 plan = relief(m / 420, 9 * e / 420) > 0.52 ? float3(0.2, 0.42, 0.2) : float3(0.2, 0.32, 0.55);
        if (frac(m.x / 640) < 0.05 || frac(m.y / 640) < 0.05) plan = 0.85;
        c = lerp(0.95, plan, dedans(r2 - 146, e));
        if (abs(w.x) + abs(w.y) < 9) c = float3(1, 0.2, 0.1);
    }
    return float4(saturate(c), 1);
}
