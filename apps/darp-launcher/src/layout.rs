#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Bounds {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }
}

pub const CLIENT_WIDTH: i32 = 1080;
pub const CLIENT_HEIGHT: i32 = 604;
pub const MIN_WIDTH: i32 = 800;
pub const MIN_HEIGHT: i32 = 520;

pub struct Layout {
    controls: [(isize, Bounds); 24],
    pub separators: [Bounds; 4],
    pub footer: Bounds,
}

impl Layout {
    pub fn for_client(width: i32, height: i32) -> Self {
        let width = width.max(MIN_WIDTH);
        let height = height.max(MIN_HEIGHT);
        let margin = (width / 24).clamp(30, 54).max((width - 1280) / 2);
        let content = width - 2 * margin;
        let right = width - margin;
        let footer = Bounds::new(0, height - 118, width, 118);
        let play_width = (content * 41 / 100).min(420);
        let play_x = right - play_width;
        let status_width = play_x - margin - 24;

        let gpu_x = margin + content * 32 / 100;
        let ram_x = margin + content * 80 / 100;
        let cpu_width = gpu_x - margin - 12;
        let gpu_width = ram_x - gpu_x - 12;
        let ram_width = right - ram_x;

        let form_top = 163;
        let row_gap = 55 + ((height - MIN_HEIGHT) / 4).min(13);
        let preset_y = form_top + row_gap;
        let input_y = preset_y + row_gap;
        let label_width = (content / 5).clamp(138, 202);
        let field_x = margin + label_width + 12;
        let field_height = 40;
        let browse_width = (content / 7).clamp(116, 148);
        let browse_x = right - browse_width;
        let dropdown_width = ((right - field_x) * 63 / 100).min(600);

        let tool_y = input_y + 74;
        let tool_space = (content - 4 * 12).min(760);
        let mut tool_x = margin;
        let mut tool = |nominal_width| {
            let width = nominal_width * tool_space / 760;
            let bounds = Bounds::new(tool_x, tool_y, width, 38);
            tool_x += width + 12;
            bounds
        };

        Self {
            controls: [
                (ID_TITLE_LBL, Bounds::new(margin, 9, 138, 57)),
                (ID_VERSION_LBL, Bounds::new(margin + 158, 28, 185, 26)),
                (ID_CPU_LBL, Bounds::new(margin, 70, cpu_width, 28)),
                (ID_CPU_VALUE, Bounds::new(margin, 99, cpu_width, 56)),
                (ID_GPU_LBL, Bounds::new(gpu_x, 70, gpu_width, 28)),
                (ID_GPU_VALUE, Bounds::new(gpu_x, 99, gpu_width, 56)),
                (ID_RAM_LBL, Bounds::new(ram_x, 70, ram_width, 28)),
                (ID_RAM_VALUE, Bounds::new(ram_x, 99, ram_width, 56)),
                (ID_GAME_LBL, Bounds::new(margin, form_top + 9, label_width, 24)),
                (
                    ID_GAME_EDIT,
                    Bounds::new(field_x, form_top, browse_x - field_x - 16, field_height),
                ),
                (ID_BROWSE_BTN, Bounds::new(browse_x, form_top, browse_width, field_height)),
                (ID_PRESET_LBL, Bounds::new(margin, preset_y + 8, label_width, 24)),
                (ID_PRESET_COMBO, Bounds::new(field_x, preset_y, dropdown_width, 32)),
                (ID_INPUT_LBL, Bounds::new(margin, input_y + 8, label_width, 24)),
                (ID_INPUT_COMBO, Bounds::new(field_x, input_y, dropdown_width, 32)),
                (ID_BACKUP_BTN, tool(168)),
                (ID_LOGS_BTN, tool(140)),
                (ID_ZIP_BTN, tool(118)),
                (ID_FSR_BTN, tool(150)),
                (ID_UPDATE_BTN, tool(184)),
                (ID_PLAY_BTN, Bounds::new(play_x, footer.y + 23, play_width, 67)),
                (ID_STATUS_LBL, Bounds::new(margin, footer.y + 10, status_width, 42)),
                (ID_FSR_LBL, Bounds::new(margin, footer.y + 54, status_width, 28)),
                (ID_CACHE_LBL, Bounds::new(margin, footer.y + 84, status_width, 28)),
            ],
            separators: [157, preset_y - 8, input_y - 8, input_y + 48]
                .map(|y| Bounds::new(margin, y, content, 1)),
            footer,
        }
    }

    pub fn controls(&self) -> &[(isize, Bounds)] {
        &self.controls
    }

    pub fn control(&self, id: isize) -> Bounds {
        self.controls.iter().find(|(key, _)| *key == id).expect("known launcher control").1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_and_footer_labels_fit_full_windows_text_lines() {
        let layout = Layout::for_client(CLIENT_WIDTH, CLIENT_HEIGHT);
        for id in [ID_CPU_LBL, ID_GPU_LBL, ID_RAM_LBL, ID_FSR_LBL, ID_CACHE_LBL] {
            assert!(layout.control(id).height >= 28, "label {id} clips a full line");
        }
        for id in [ID_CPU_VALUE, ID_GPU_VALUE, ID_RAM_VALUE] {
            assert!(layout.control(id).height >= 56, "value {id} clips wrapped text");
        }
    }

    #[test]
    fn utility_row_stays_above_play_footer() {
        let layout = Layout::for_client(MIN_WIDTH, MIN_HEIGHT);
        let first = layout.control(ID_BACKUP_BTN);
        for id in [ID_LOGS_BTN, ID_ZIP_BTN, ID_FSR_BTN, ID_UPDATE_BTN] {
            assert_eq!(layout.control(id).y, first.y);
        }
        assert!(first.y + first.height < layout.footer.y);
        assert!(layout.control(ID_PLAY_BTN).y > layout.footer.y);
    }

    #[test]
    fn hardware_and_actions_fit_at_minimum_and_large_sizes() {
        for (width, height) in [(800, 520), (1080, 604), (1440, 850)] {
            let layout = Layout::for_client(width, height);
            let all = layout.controls();
            for (index, (_, bounds)) in all.iter().enumerate() {
                assert!(bounds.x >= 0 && bounds.y >= 0, "{bounds:?}");
                assert!(bounds.x + bounds.width <= width, "{bounds:?}");
                assert!(bounds.y + bounds.height <= height, "{bounds:?}");
                for (_, other) in &all[index + 1..] {
                    assert!(
                        bounds.x + bounds.width <= other.x
                            || other.x + other.width <= bounds.x
                            || bounds.y + bounds.height <= other.y
                            || other.y + other.height <= bounds.y,
                        "{bounds:?} overlaps {other:?} at {width}×{height}"
                    );
                }
            }
            assert_eq!(layout.footer.y + layout.footer.height, height);
        }
    }
}
use super::{
    ID_BACKUP_BTN, ID_BROWSE_BTN, ID_CACHE_LBL, ID_CPU_LBL, ID_CPU_VALUE, ID_FSR_BTN, ID_FSR_LBL,
    ID_GAME_EDIT, ID_GAME_LBL, ID_GPU_LBL, ID_GPU_VALUE, ID_INPUT_COMBO, ID_INPUT_LBL, ID_LOGS_BTN,
    ID_PLAY_BTN, ID_PRESET_COMBO, ID_PRESET_LBL, ID_RAM_LBL, ID_RAM_VALUE, ID_STATUS_LBL, ID_TITLE_LBL,
    ID_UPDATE_BTN, ID_VERSION_LBL, ID_ZIP_BTN,
};
