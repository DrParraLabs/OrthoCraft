# Roadmap (nota): módulo de alineadores — evaluación de ClearAligner.AI

**Fecha:** 2026-12-29 · **Autor:** Juanito (evaluación, chat principal) · **Estado: NOTA DE ROADMAP**
**No es una tarea aprobada.** No implementar nada de esto sin una orden explícita de Alfonso.
Este documento existe para que la evaluación no se pierda y, si Alfonso lo decide después,
pueda convertirse en prompt para Antigravity. Es una pista **separada** del trabajo
DenCT/CPR del módulo DICOM (`docs/revision-denct-cpr-2026-12-29.md`), que sigue su curso.

---

## 1. Qué es realmente ClearAligner.AI

Verificado en su página (clearaligner.ai/for-dentists): un **servicio por caso, sin
suscripción** — planificación US$19, diseño de alineadores US$79, diseño manual US$159.

La planificación **no la hace la web**: la hace «AlignerBot» dentro de **GuideMia
OrthoPlus**, software ortodóncico con aprobación **FDA 510(k)**. La parte web es la
vitrina:

- Subida de escaneos intraorales (STL/PLY/OBJ en mordida, con reparación de agujeros
  menores).
- Formulario de prescripción (attachments, dientes ausentes, parámetros opcionales).
- Visor 3D para revisar el plan: movimiento por diente, staging, IPR.
- Trabajo colaborativo con colegas.
- Descargas: modelos de arco por etapa para imprimir y termoformar, o modelos de
  alineador.

Sus propios términos dejan la **responsabilidad clínica en el dentista que prescribe**.

## 2. Veredicto: dos mitades muy distintas

**La vitrina — implementable en OrthoCraft.** Formulario de caso, visor 3D del plan,
revisión diente por diente, staging e IPR visibles, exportación de modelos por etapa.
Es interfaz y geometría; calza con lo que el proyecto ya hace.

**El motor que planifica solo — es otra liga.** Del escaneo al setup con etapas es la
parte de OrthoPlus: años de desarrollo y una aprobación FDA encima. En OrthoCraft sería
el módulo más grande del proyecto, con prerequisitos que hoy no existen (sección 3).

## 3. Prerequisitos que hoy no existen en OrthoCraft

a. **Pipeline de mallas de escaneo intraoral (STL/PLY).** Lo 3D actual de OrthoCraft es
   CBCT/cefalometría, no escaneos intraorales.
b. **Segmentación de dientes por malla con un modelo abierto**, como módulo separado y
   acreditado, según la arquitectura y la licencia PolyForm Noncommercial del proyecto.
c. **Motor de staging determinista:** límites típicos por etapa (~0,25 mm de traslación
   y ~2° de rotación por alineador), detección de colisiones, planificación de IPR y
   attachments.
d. **Carga de validación real.** Un plan que se imprime y se termoforma es un
   tratamiento. El posicionamiento debe ser «el dentista revisa y aprueba todo», igual
   que hace el propio ClearAligner con sus términos.

## 4. Roadmap por fases propuesto

- **Fase 1:** importar STL/PLY + visor de mallas de escaneo intraoral.
- **Fase 2:** módulo de segmentación dental (modelo abierto, módulo separado acreditado).
- **Fase 3:** setup manual con límites de movimiento por etapa y chequeo de colisiones.
  Útil y entregable por sí solo: ya elimina el costo por caso de la planificación
  externa.
- **Fase 4:** staging automático + exportación de STL por etapa.

## 5. Incentivo y alcance

- **Incentivo:** local y sin costo por caso, contra US$19–79 por caso afuera.
- **Alcance:** esto es un módulo **nuevo** de alineadores, distinto del trabajo
  DenCT/CPR del módulo DICOM en curso. Son pistas separadas; no mezclar en los mismos
  commits ni en la misma pasada de trabajo.
- **Licencia:** cualquier modelo de segmentación entra como módulo descargable por
  separado y acreditado a su creador, como el resto de los modelos del proyecto; el
  núcleo sigue PolyForm Noncommercial.
