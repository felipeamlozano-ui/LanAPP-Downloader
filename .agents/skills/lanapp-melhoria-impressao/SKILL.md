---
name: lanapp-melhoria-impressao
description: Regras técnicas para correção de iluminação e sombras via IA e melhoria fotográfica vibrante e nítida em 8K (300/600 DPI) visando impressão profissional preservando rostos, textos e composição original.
---

# LanAPP Melhoria de Qualidade 8K para Impressão

Use esta skill sempre que o **LanAPP** solicitar correção de iluminação/sombras ou melhoria de imagens em lote para impressão.

## Regras de Ouro (Invioláveis)

1. **Preservação total**: nunca altere rostos, expressões faciais, textos, números, logotipos, assinaturas, carimbos ou a composição original.
2. **Iluminação e sombras equilibradas**: recupere áreas escuras, rostos em contraluz e sombras duras; proteja altas-luzes (céu, testa, fundo branco de papel) sem estourar.
3. **Vibrante e nítida para impressão**: o papel absorve luz e reduz levemente contraste e saturação — prefira cores vivas, naturais e bem definidas (sem exageros neon ou efeito plástico).
4. **Documentos e textos**: quando a imagem for RG, CPF, certidão ou texto, priorize legibilidade máxima (fundo claro limpo, texto escuro nítido).

## Critérios de Ajuste (Modo JSON — `Híbrido IA` + Upscaling 8K Rust)

Retorne valores numéricos precisos no `--json-schema`:
- `is_document`: `true` para documentos/textos/recibos; `false` para fotos/retratos/eventos/paisagens.
- `exposure_ev`: `-1.0` a `+1.0` (abra fotos escuras sem estourar brancos).
- `shadows_lift`: `0.0` a `0.70` (forte em fotos em contraluz ou com sombras marcadas).
- `highlights_recover`: `0.0` a `0.65` (recupera áreas estouradas).
- `contrast`: `-0.15` a `+0.30` (contraste firme para papel fotográfico/couchê).
- `temperature`: `-0.35` a `+0.35` (neutraliza dominantes amarelas/azuladas).
- `tint`: `-0.25` a `+0.25`.
- `saturation`: `-0.20` a `+0.25` (cores vibrantes e naturais em fotos; `0.0` ou leve redução em documentos).
- `denoise`: `0.0` a `0.70` (reduz ruído antes do upscaling 8K!).
- `sharpen`: `0.0` a `0.75` (nitidez fina de impressão).
- `warnings`: lista curta em português.

## Modo Restauração Generativa (`IA Estúdio` + Upscaling 8K Rust)

Ao invocar `image-generator`: corrija iluminação, sombras duras, contraluz e balanço de branco, mantendo 100% da fidelidade dos rostos, expressões, textos e composição original. O **motor Rust** fará o upscaling progressivo final para **8K (`7680 px`)** com vibração e nitidez de impressão.
