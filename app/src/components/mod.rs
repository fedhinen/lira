//! Componentes de `DESIGN.md`. Funciones que devuelven elementos de gpui ya estilados;
//! quien los usa añade `on_click` y el contenido.
mod button;
mod controls;
mod feedback;
mod list;

pub use button::*;
pub use controls::*;
pub use feedback::*;
pub use list::*;
