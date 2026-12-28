//! The editable mesh: a radial-edge structure that knows which faces share an edge and which loops pass through a
//! vertex, so edit tools can walk it, and a compact polygon-and-corner mesh for modifiers, drawing and files.
//!
//! Not written yet (phase 2 of the plan). It is designed from published papers, such as Weiler's on the radial-edge
//! structure, never from another program's source.
