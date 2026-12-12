<img src="assets/icon.svg" width="64" height="64" alt="">

# Danva

Editor de diseño nativo para Windows, hecho con Rust y [gpui](https://gpui.rs). La meta es crear pósters, publicaciones para redes, franelas, tazas y termos en un mismo espacio de trabajo, con el modelo de documento preparado para impresión profesional.

![Danva en Windows](assets/preview.png)

## Estado actual — Fases 1, 2, imágenes, fondo, vectores y upscale

La app ya permite trabajar con formas, imágenes, recortes, vectores y superresolución con IA local:

- Ventana nativa con barra superior, herramientas, capas e inspector.
- Lienzo con zoom, paneo y ajuste automático a la ventana.
- Formatos: A4, póster A2, post 1:1, historia 9:16, franela y taza.
- Herramientas: seleccionar, rectángulo, elipse y mano.
- Creación de formas arrastrando (o con un clic para un tamaño por defecto).
- **Importar imágenes** con el botón, la tecla `I`, arrastrando desde el Explorador o abriendo la app con una ruta.
- **Drag & drop** de archivos sobre cualquier parte de la ventana.
- Imágenes como capas: mover, redimensionar y ordenar.
- **Proporción bloqueada** al arrastrar esquinas de una imagen; `Shift` permite deformar a propósito.
- Inspector de imagen con tamaño nativo, **DPI efectivo** y advertencias de impresión.
- Capas con visibilidad y orden Z.
- Snapping a la página y a otros objetos, con guías rosas.
- Deshacer/rehacer, duplicar y atajos de teclado.
- Guías de impresión: sangrado y área segura, con DPI y medidas físicas en la barra de estado.
- Paleta de color y redondeo de esquinas para rectángulos.
- AssetStore con hash de contenido; el documento solo guarda IDs. Los originales se copian a `%LOCALAPPDATA%\Danva\assets`.
- **Quitar fondo** con U2-Net: inferencia 100% local, en segundo plano, sin bloquear la UI.
- El recorte es **no destructivo**: se crea un asset derivado con transparencia, el original se conserva y **Restaurar original** vuelve atrás; también funciona con `Ctrl+Z`.
- **Vectorizar** con VTracer: sin modelo ni GPU, en segundo plano. Genera un SVG real, muestra una vista previa hasta 4× y permite **Guardar SVG…**; el original también se conserva.
- **Subir resolución** con Real-ESRGAN x4plus: 2× o 4×, por mosaicos, con transparencia y progreso. Usa **DirectML** en la GPU y cae a CPU si no está disponible.
- **Flujo completo**: un solo botón hace **upscale ×2 → quitar fondo → vectorizar SVG**, con progreso por etapa. El resultado final es un SVG limpio y no destructivo.
- **Ajustes → Modelos de IA** (engranaje en la barra superior): estado de U2-Net y Real-ESRGAN, tamaño, licencia, descarga con progreso y verificación SHA-256, y opción de eliminar.

Todavía no guarda el documento ni exporta imágenes/PDF. Eso llega en las siguientes fases.

## Requisitos (Windows)

1. Instalar Rust con [rustup](https://rustup.rs). El repo usa el toolchain `stable` y el target `x86_64-pc-windows-msvc`.
2. Instalar **Visual Studio Build Tools 2022** con la carga de trabajo **Desarrollo para el escritorio con C++**. Incluye MSVC y el Windows SDK, que Rust necesita para enlazar.

Comprobar en una terminal nueva:

```powershell
rustc --version
cargo --version
```

## Ejecutar

```powershell
cargo run -p danva
```

También puedes abrir una imagen directamente:

```powershell
cargo run -p danva -- "C:\ruta\a\mi-imagen.png"
```

La primera compilación de gpui tarda unos minutos.

## Controles

| Acción | Atajo |
| --- | --- |
| Importar imagen | `I` |
| Arrastrar imagen | Desde el Explorador a la ventana |
| Seleccionar | `V` |
| Rectángulo | `R` |
| Elipse | `O` |
| Mano / pan | `H` |
| Mover el lienzo | `Espacio` + arrastrar, o botón central |
| Zoom | `Ctrl` + rueda |
| Ajustar a ventana | `Ctrl+0` |
| Tamaño real | `Ctrl+1` |
| Deshacer / rehacer | `Ctrl+Z` / `Ctrl+Shift+Z` |
| Duplicar | `Ctrl+D` |
| Traer al frente / enviar al fondo | `Ctrl+]` / `Ctrl+[` |
| Eliminar | `Supr` o `Retroceso` |
| Mover 1 px / 10 px | Flechas / `Shift` + flechas |
| Cancelar arrastre o selección | `Esc` |
| Modelos de IA | Engranaje ⚙ en la barra superior |
| Quitar fondo | Imagen seleccionada → inspector → **Quitar fondo** |
| Vectorizar | Imagen seleccionada → inspector → **Vectorizar SVG** |
| Subir resolución | Imagen seleccionada → inspector → **Upscalear 2× / 4×** |
| Flujo completo | Imagen seleccionada → **Procesar todo · ×2** |

Al dibujar, mantén `Shift` para crear un cuadrado o un círculo.

## Estructura

```
crates/
  danva-core/   Modelo de documento, geometría, presets, historial y snapping
  danva/        App gpui: editor, lienzo, paneles, tema visual, AssetStore y ajustes
  danva-ai/     Inferencia local ONNX (U2-Net) y decodificación de assets
```

El motor está separado de gpui a propósito. La idea es que el mismo documento alimente más adelante la exportación a PNG/PDF y el render de impresión sin duplicar la lógica.

## Pruebas

Guía reproducible con la imagen `test-assets/yoshi.jpg` (735 × 1027): [docs/testing-images.md](docs/testing-images.md).

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets
```

Ahora mismo pasan **35 tests** (22 del motor, 9 de la app y 4 de IA). Los tests de modelos usan U2-Net, Real-ESRGAN y Yoshi locales, así que se saltan si no están instalados; los de vectorización no necesitan modelo.

## Notas de impresión

El documento guarda tamaño en píxeles, DPI, sangrado y área segura. Los presets de imprenta usan 300 DPI y 3 mm de sangrado. La exportación con CMYK/ICC y PDF vectorial es una fase posterior; el modelo ya está preparado para ello.

## IA local

La inferencia es **100% local**. Los modelos se descargan opcionalmente desde **Ajustes → Modelos de IA** y, una vez instalados, la app funciona sin internet. No hay cuentas, telemetría ni subida de imágenes.

- **Quitar fondo:** U2-Net (Apache-2.0, 176 MB, CPU). El modelo se guarda en `%LOCALAPPDATA%\Danva\models\u2net.onnx` y se reutiliza entre recortes.
- **Vectorizar:** VTracer 1.0 (sin modelo ni GPU). Convierte logos e ilustraciones planas en SVG y conserva la transparencia. Los SVG se guardan en `%LOCALAPPDATA%\Danva\vectors`.
- **Subir resolución:** Real-ESRGAN x4plus (BSD-3-Clause, 34 MB) por mosaicos de 192 px con 16 px de solape. Usa DirectML con GPU y CPU como fallback. Los modelos se guardan en `%LOCALAPPDATA%\Danva\models`.
- **Flujo completo:** encadena los tres en un solo trabajo y en un único paso de undo. El vectorizador limpia el borde suave del recorte antes de trazar para que no quede un halo blanco tipo sticker.

El plan técnico y las decisiones de modelos están en [docs/ai.md](docs/ai.md).

## Siguientes fases

1. Máscara editable con pincel y vista antes/después.
2. Texto: tipografía, wrapping y edición en el lienzo.
3. Exportación PNG/JPG/PDF y presets de imprenta.
4. Plantillas, assets y fuentes.
5. Guardado y apertura de documentos.
