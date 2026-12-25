pub mod appearance;
pub mod layout;
pub mod login;

use crate::adapter::Adapter;

pub fn all_adapters() -> Vec<Box<dyn Adapter>> {
    let mut adapters = appearance::all_appearance_adapters();
    adapters.extend(layout::all_layout_adapters());
    adapters.extend(login::all_login_adapters());
    adapters
}
