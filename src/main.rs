mod app;
mod appearance;
mod audio;
mod camera;
mod character;
mod chat;
mod debug;
mod effects;
mod feedback;
mod hud;
mod input;
mod inventory;
mod item;
mod launcher;
mod menu;
mod net;
mod player;
mod render;
mod save;
mod scene;
mod settings;
mod text_input;
mod voxel;
mod weapon;

fn main() -> anyhow::Result<()> {
    app::run()
}
