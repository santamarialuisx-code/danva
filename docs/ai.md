# IA local en Danva — plan técnico

## Estado de implementación

- ✅ Imágenes, AssetStore con hash de contenido e `ImageNode` no destructivo.
- ✅ Campo `mask` preparado en `ImageContent` para el recorte por IA.
- ✅ Inspector con tamaño nativo, DPI efectivo y advertencias de impresión.
- ✅ **Ajustes → Modelos de IA** con U2-Net y Real-ESRGAN: estado, tamaño, licencia, descarga con progreso, verificación SHA-256 y borrado.
- ✅ **Quitar fondo** integrado en el inspector de imagen: inferencia local en segundo plano, asset derivado con transparencia, **Restaurar original** y undo.
- ✅ **Upscale con Real-ESRGAN x4plus**: 2×/4×, mosaicos de 192 px, DirectML con fallback a CPU, progreso y resultado no destructivo.
- ✅ **Flujo completo**: un botón encadena **upscale ×2 → quitar fondo → vectorizar** en un solo trabajo y un solo undo.
- ✅ Sesiones de ONNX Runtime cacheadas por modelo; los assets con extensión `.img` se decodifican por contenido.
- ✅ **Vectorización con VTracer 1.0**: trabajo en segundo plano, SVG real guardado en `%LOCALAPPDATA%\Danva\vectors`, vista previa rasterizada a 4× y **Guardar SVG…**.
- ✅ `ImageContent.vector` conserva el asset SVG; **Restaurar original** limpia el vector y el historial cubre la operación.
- ✅ Ajustes de trazado pensados para ilustraciones planas: 16 colores, `layer_difference = 32`, filtro de motas y simplificación de curvas.
- 🔲 UI de máscaras y pincel de refinamiento.
- 🔲 Cancelación de descargas y trabajos en curso.
- 🔲 Pintar el SVG nativo en el lienzo a cualquier zoom (hoy se usa una vista rasterizada a 4×).
- 🔲 Cola de trabajos con prioridad y varios trabajos simultáneos.

## Decisiones cerradas

- **Inferencia 100% local**: las imágenes nunca salen de la máquina.
- **Modelos bajo demanda**: no se empaquetan en la app. Se descargan desde **Ajustes → Modelos de IA**.
- **Sin internet después de descargar**: una vez instalados los modelos, todo funciona offline.
- **Prioridades iniciales**: quitar fondo, subir resolución y vectorizar.
- **App personal**: se pueden usar modelos con licencias no comerciales, pero registrando siempre la licencia de cada modelo.
- **Windows-first**: RTX 4060, Ryzen 5 5500, 16 GB de RAM, Windows 11.
- **Quitar fondo**: U2-Net (Apache-2.0) sobre ONNX Runtime en CPU. BiRefNet tiene mejor calidad de bordes, pero usa `DeformConv`, que DirectML no soporta y este equipo no tiene CUDA; queda como opción futura.
- **Upscale**: Real-ESRGAN (x4plus/anime) por mosaicos y con objetivo de DPI.
- **Vectorización**: VTracer 1.0 (MIT/Apache), sin modelo ni GPU.

La descarga de modelos es la única operación de red. No habrá telemetría, cuentas ni subida automática de imágenes.

## Fuera de alcance de la primera fase de IA

- Generación de imágenes desde texto.
- Inpainting/generative fill.
- Asistente conversacional.
- Sincronización en la nube.

Esas funciones pueden llegar después, pero no condicionan la arquitectura inicial.

## Arquitectura

```text
UI gpui
  └─ Ajustes → Modelos de IA
  └─ Panel "Mejorar con IA"
       └─ AiJobQueue
            └─ trait AiEngine
                 ├─ LocalOnnxEngine   (DirectML / CUDA / CPU)
                 └─ VectorizeEngine   (VTracer)
  └─ AssetStore (original, derivados, máscaras, miniaturas)
  └─ Documento (nodos de imagen no destructivos)
```

### Crate nuevo: `danva-ai`

Responsabilidades:

- Definir trabajos (`AiJob`), progreso, cancelación y errores.
- Ejecutar modelos locales sin bloquear la UI.
- Gestionar la carga/descarga de modelos.
- Exponer un trait para que la UI no sepa si el trabajo es ONNX, VTracer o, en el futuro, otro motor.

```rust
pub trait AiEngine {
    fn capabilities(&self) -> Capabilities;
    fn run(&self, job: AiJob, progress: ProgressSink, cancel: CancelToken) -> Result<AiOutput>;
}

pub enum AiJob {
    RemoveBackground { asset: AssetId, model: ModelId },
    Upscale { asset: AssetId, target: UpscaleTarget, model: ModelId },
    Vectorize { asset: AssetId, options: VectorizeOptions },
}

pub struct AiOutput {
    pub image: Option<AssetId>,
    pub mask: Option<AssetId>,
    pub vector: Option<AssetId>,
    pub metadata: AiMetadata,
}
```

### AssetStore

- Almacén con direccionamiento por contenido (BLAKE3).
- Guarda originales, derivados, máscaras y miniaturas.
- Evita duplicados: la misma imagen procesada dos veces reutiliza el asset.
- En esta etapa vive en `%LOCALAPPDATA%\Danva\assets`; cuando exista guardado de documentos, pasará a una carpeta del proyecto.
- El historial guarda **IDs de assets**, nunca los bytes de la imagen.
- Borrado diferido: un asset se elimina cuando ningún documento lo referencia.

### Documento no destructivo

- `ImageNode` referencia un `AssetId` original.
- Las operaciones de IA crean un asset derivado y un `Effect` en el nodo.
- El original nunca se modifica.
- La UI puede alternar entre original y resultado, y descartar el efecto.
- El export elige el derivado de mayor calidad y aplica la máscara.

### Cola de trabajos

- Trabajos en segundo plano con progreso y cancelación.
- Un solo trabajo de GPU a la vez para no agotar la VRAM.
- Los trabajos de CPU pueden ir en paralelo con límite.
- La app sigue usable mientras se procesa.
- La UI recibe eventos de progreso y refresca solo cuando hace falta.

### Runtime local

- **ONNX Runtime** para los modelos de imagen, con **DirectML** para el upscaler (GPU) y fallback automático a CPU.
- **VTracer** para vectorización, sin GPU.
- Un solo entorno de ONNX Runtime por proceso y una sesión cacheada por modelo; `ort` no permite inicializar dos entornos.
- Upscaling por mosaicos fijos de 192×192 con 16 px de solape. Los tamaños fijos permiten que DirectML especialice el grafo una sola vez.

### Gestor de modelos

Ubicación: `Ajustes → Modelos de IA`, accesible desde un botón de ajustes en la barra superior.

Cada modelo muestra:

- Nombre y función.
- Tamaño en disco.
- Estado: no instalado, descargando, instalado, actualizable.
- Licencia y enlace a su ficha.
- Requisitos de hardware.
- Botones Descargar / Eliminar.
- Progreso y opción de cancelar.
- Estado de aceleración: CUDA, DirectML o CPU.

Primera carga: la app no trae modelos. Si el usuario intenta usar una función sin el modelo instalado, el aviso lo remite a esta pantalla.

Implementado para U2-Net y Real-ESRGAN: estado instalado, tamaño, licencia, descarga con progreso, hash SHA-256 y eliminación. Pendiente: cancelar una descarga en curso y mostrar la aceleración detectada (CPU/DirectML/CUDA).

## Funciones de la primera fase

### 1. Quitar fondo

**Entrada**: imagen.
**Salida**: máscara alfa + imagen derivada con transparencia.

- ✅ Modelo implementado: **U2-Net** (Apache-2.0, 176 MB) sobre ONNX Runtime CPU. Preprocesado 320×320, normalización ImageNet y máscara reescalada al tamaño nativo.
- ✅ Trabajo en segundo plano: la UI sigue respondiendo; el inspector muestra **Procesando…**.
- ✅ Resultado no destructivo: `ImageContent.original` conserva el asset de entrada y `asset` apunta al derivado con alfa.
- ✅ **Restaurar original** y undo recuperan la imagen sin recorte.
- ✅ El AssetStore deduplica el PNG derivado por hash.
- 🔲 Máscara editable con pincel para recuperar o quitar zonas.
- 🔲 Opción "conservar sombra" y vista antes/después.
- Para franelas y tazas, la salida conserva transparencia real, no un fondo blanco.

### 2. Subir resolución

**Entrada**: imagen.
**Salida**: imagen derivada a mayor resolución.

- ✅ Modelo: **Real-ESRGAN x4plus** (BSD-3-Clause, 34 MB) exportado a ONNX. Se descarga desde Ajustes.
- ✅ Opciones **2× y 4×**; el modelo siempre infiere a 4× y el resultado 2× se reduce con Lanczos.
- ✅ **Sugerencia de impresión**: la tarjeta calcula la escala necesaria para 300 dpi según el tamaño colocado.
- ✅ Límite de **32 MP** de salida 4× para evitar archivos y consumos de memoria imposibles.
- ✅ Mosaicos de 192×192 con 16 px de solape, preprocesado RGB [0,1] y canal alfa reescalado por separado.
- ✅ Progreso por mosaico, ejecución en segundo plano y **Restaurar original** / undo.
- ✅ DirectML en la GPU con fallback a CPU; validado en esta máquina con un tile de 192 en ~0.36 s (GPU) frente a ~4.1 s (CPU).
- 🔲 Cancelación a mitad del upscale.
- 🔲 Comparador antes/después.
- Aviso: la IA inventa detalle; no sustituye una foto original buena.
- Para texto/logos, recomendar vectorizar en lugar de escalar.

Cálculo de destino:

```text
pixeles_necesarios = (tamano_cm / 2.54) * dpi_objetivo
```

Si una imagen va a ocupar 20 cm a 300 DPI, necesita unos 2362 px de ancho. No se escala más de lo necesario.

### 3. Vectorizar

**Entrada**: imagen (idealmente un logo con fondo ya quitado).
**Salida**: SVG editable y asset vectorial.

- ✅ Motor: **VTracer 1.0** (Rust), sin GPU y sin modelo.
- ✅ Sin límite de tamaño arbitrario: si supera 2048 px por lado se reduce para trazar; el SVG conserva la proporción.
- ✅ Configuración para ilustraciones planas: `Preset::Poster`, 16 colores, `Hierarchical::Cutout`, `layer_difference = 32`, filtro de motas y `simplify = 1.0`.
- ✅ Vista previa a 4× (máximo 4096 px), suficiente para inspeccionar a 300–400 % de zoom.
- ✅ Limpieza del matte antes de trazar: se binariza el alfa y se erosiona 1–4 px según el tamaño; así el borde suave del recorte no se convierte en un halo blanco opaco.
- ✅ **Guardar SVG…** con nombre amigable desde el inspector.
- ✅ Los SVG se deduplican por hash en `%LOCALAPPDATA%\Danva\vectors`.
- Ideal para franelas, tazas y termos: el vector imprime nítido a cualquier tamaño.
- Si la imagen tiene fondo, conviene quitarlo antes de vectorizar; si no, el SVG incluye ese fondo.
- No prometer vectorización perfecta de fotos; está pensada para logos e ilustraciones planas.

## UI propuesta

- Botón de ajustes (engranaje) en la barra superior.
- Modal/pantalla de **Ajustes** con pestaña **Modelos de IA**.
- En el inspector de una imagen, sección **IA LOCAL**:
  - Flujo completo (upscale → fondo → SVG).
  - Quitar fondo.
  - Subir resolución (2×/4×).
  - Vectorizar y guardar SVG.
- Cada acción muestra estado, modelo requerido y progreso.
- Los resultados se aplican como efecto no destructivo.
- El flujo completo registra un solo snapshot de historial.

## Impresión

- La IA trabaja en sRGB; la conversión a CMYK/ICC ocurre después, en exportación.
- Conservar el perfil de color original cuando exista.
- Marcar los assets derivados con metadatos de IA para el preflight.
- Avisar si una imagen sigue por debajo de 200/300 DPI después del upscale.
- No usar upscale generativo como excusa para textos/logos: vectorizar o rehacer.
- Guardar la procedencia: modelo, versión, parámetros y fecha.

## Rendimiento esperado en este equipo

- RTX 4060: suficiente para quitar fondos y upscaling 2x/4x por mosaicos.
- 16 GB de RAM: procesar por tiles y no cargar varios modelos a la vez.
- Un trabajo de GPU simultáneo.
- Tiempos orientativos se medirán con las primeras integraciones; no se prometen hasta tener benchmarks reales.

## Licencias

- Registrar la licencia de cada modelo en el manifiesto.
- Preferir MIT/Apache/BSD cuando sea posible.
- Para uso personal hay más margen; si algún día la app se vende, revisar todas las licencias antes de publicar.
- La licencia del modelo debe mostrarse en el gestor antes de descargarlo.

## Dependencias y orden de implementación

La IA necesita imágenes, máscaras y assets. Por eso el orden técnico es:

1. **Imágenes, assets y máscaras** en el documento.
2. **Infraestructura de IA**: `danva-ai`, cola de trabajos, AssetStore, gestor de modelos y ajustes.
3. **Quitar fondo**.
4. **Subir resolución**.
5. **Vectorizar**.
6. **Texto y exportación** (pueden ir en paralelo según prioridad).
7. Generativas/inpainting, solo si más adelante hacen falta.

## Criterios de aceptación de la primera entrega de IA

- ✅ Importar una imagen y verla en el lienzo.
- ✅ Descargar un modelo desde Ajustes con progreso y verificación de hash.
- ✅ Quitar el fondo, deshacer y recuperar el original.
- ✅ Funcionar sin internet una vez descargado el modelo.
- ✅ No enviar ninguna imagen a ningún servidor.
- ✅ Vectorizar una imagen, ver la vista previa y guardar el SVG.
- ✅ Subir resolución 2×/4× con progreso, sin bloquear la UI y con sugerencia de 300 dpi.
- ✅ Flujo completo upscale → fondo → SVG con un solo botón.
- ✅ Usar DirectML con fallback a CPU.
- 🔲 Máscara editable y vista antes/después.
- 🔲 Renderizar el SVG nativo en el lienzo a cualquier zoom.
- 🔲 Cancelar descargas y trabajos en curso.

## Preguntas abiertas

- Modelo definitivo de segmentación (calidad vs licencia).
- Si conviene añadir el modelo anime 6B como alternativa para ilustración.
- Cómo exponer los SVG al exportador (la app ya guarda el asset y permite guardarlo; falta el render nativo en el lienzo).
- Si el usuario quiere procesar lotes de imágenes o solo una a la vez.
