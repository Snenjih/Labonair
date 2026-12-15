use labonair_command_palette::{Command as PaletteCommand, DynamicRows, PaletteData};
use labonair_command_palette_core::SubmenuRegistry;
use labonair_commands_core::CommandDescriptor;

pub(crate) fn build_palette_data(
    commands: Vec<CommandDescriptor>,
    submenus: SubmenuRegistry,
    dynamic_rows: Option<DynamicRows>,
) -> PaletteData {
    PaletteData {
        commands: commands
            .into_iter()
            .filter(CommandDescriptor::appears_in_palette)
            .map(PaletteCommand::from_descriptor)
            .collect(),
        submenus,
        dynamic_rows,
    }
}
