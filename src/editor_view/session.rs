//! Document commands shared by toolbar, menus and keyboard.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Number {
    X,
    Y,
    Layer,
    Width,
    Depth,
    Height,
}
impl Number {
    pub(super) fn step(self) -> i32 {
        if self == Self::Height {
            i32::from(l2j::HEIGHT_STEP)
        } else {
            1
        }
    }
}
impl EditorSession {
    pub(super) fn value(&self, field: Number) -> i32 {
        match field {
            Number::X => self.ui.selected.x as i32,
            Number::Y => self.ui.selected.y as i32,
            Number::Width => self.ui.brush_width as i32,
            Number::Depth => self.ui.brush_height as i32,
            Number::Layer => self.ui.visible_layer as i32,
            Number::Height => self
                .document
                .cell(self.ui.selected)
                .map_or(0, |cell| i32::from(cell.height)),
        }
    }
    pub(super) fn number(&mut self, field: Number, value: i32) {
        if !self.loaded {
            return;
        }
        let ui = &mut self.ui;
        match field {
            Number::X => ui.selected.x = value.clamp(0, l2j::MAP_CELLS as i32 - 1) as usize,
            Number::Y => ui.selected.y = value.clamp(0, l2j::MAP_CELLS as i32 - 1) as usize,
            Number::Layer => {
                ui.visible_layer = value.clamp(0, self.max_layer_count as i32 - 1) as usize;
                ui.selected.layer = ui.visible_layer;
            }
            Number::Width => {
                ui.brush_width = value.clamp(1, 256) as usize;
                return;
            }
            Number::Depth => {
                ui.brush_height = value.clamp(1, 256) as usize;
                return;
            }
            Number::Height => {
                self.apply(EditorAction::SetHeight(value.clamp(
                    i32::from(l2j::MIN_EDITABLE_HEIGHT),
                    i32::from(l2j::MAX_EDITABLE_HEIGHT),
                )));
                return;
            }
        }
        ui.selection.clear();
        ui.line_start = None;
        ui.rectangle_start = None;
        ui.selection_hidden = !self
            .document
            .cell(ui.selected)
            .is_some_and(|cell| cell.height != NULL_HEIGHT);
        ui.status = if ui.selection_hidden {
            "A camada visível não existe nesta coluna.".into()
        } else {
            format!(
                "Geo {}, {} · L{}",
                ui.selected.x, ui.selected.y, ui.selected.layer
            )
        };
        self.overlay_dirty = true;
    }
}

pub(super) struct EditorSession {
    pub(super) document: Document,
    pub(super) loaded: bool,
    pub(super) ui: EditorUi,
    pub(super) max_layer_count: usize,
    pub(super) pending_line: Option<LayerAddress>,
    pub(super) picker: Option<ProjectPicker>,
    pub(super) invalid_field: Option<ProjectPicker>,
    pub(super) overlay_dirty: bool,
}

impl EditorSession {
    pub(super) fn new(document: Document, loaded: bool, ui: EditorUi) -> Self {
        let max_layer_count = document.max_layer_count().max(1);
        Self {
            document,
            loaded,
            ui,
            max_layer_count,
            pending_line: None,
            picker: None,
            invalid_field: None,
            overlay_dirty: false,
        }
    }
    pub(super) fn apply(&mut self, action: EditorAction) {
        let bx = self.ui.selected.x / 8;
        let by = self.ui.selected.y / 8;
        if !matches!(action, EditorAction::None | EditorAction::OpenProject) && (!self.loaded) {
            self.ui.status = "Carregue o cliente e a geodata antes de editar.".into();
            return;
        }
        if self.ui.selection_hidden
            && matches!(
                action,
                EditorAction::RestoreBlock
                    | EditorAction::Convert(_)
                    | EditorAction::ApplyPreset(_)
                    | EditorAction::SetHeight(_)
            )
        {
            self.ui.status = "Selecione uma célula antes de editar.".into();
            return;
        }
        match action {
            EditorAction::None | EditorAction::OpenProject => return,
            EditorAction::Save => self.save_opened_file(),
            EditorAction::Undo => {
                if self.document.undo() {
                    self.follow_floors(true);
                    self.after_edit("Operação desfeita.");
                }
            }
            EditorAction::Redo => {
                if self.document.redo() {
                    self.follow_floors(false);
                    self.after_edit("Operação refeita.");
                }
            }
            EditorAction::RestoreBlock => match self.document.restore_block(bx, by) {
                Ok(true) => self.after_edit("Bloco restaurado a partir do arquivo-base."),
                Ok(false) => self.ui.status = "O bloco já corresponde ao arquivo-base.".into(),
                Err(error) => self.ui.status = format!("Falha ao restaurar: {error}"),
            },
            EditorAction::Convert(target) => {
                let result = self.document.convert_to_type(bx, by, target);
                self.convert(result);
            }
            EditorAction::ApplyPreset(mask) => self.apply_preset(mask),
            EditorAction::SetHeight(height) => self.apply_height(height),
        }
    }

    fn convert(&mut self, result: Result<bool>) {
        match result {
            Ok(true) => self.after_edit("Conversão aplicada."),
            Ok(false) => self.ui.status = "O bloco já está nesse formato.".into(),
            Err(error) => self.ui.status = format!("Conversão recusada: {error}"),
        }
    }

    fn apply_preset(&mut self, mask: u8) {
        let targets = Self::edit_targets(&self.ui);
        if targets.is_empty() {
            self.ui.status = "Selecione uma célula antes de aplicar um preset.".into();
            return;
        }
        let result = self.document.force_set_nswe(
            targets.iter().copied(),
            mask,
            format!("Preset NSWE {mask:04b}"),
        );
        if result.changed_cells == 0 {
            self.ui.status = if result.rejected_links.is_empty() {
                "As células selecionadas já usavam esse preset.".into()
            } else {
                result.rejected_links.join(" | ")
            };
        } else {
            self.after_edit(&format!(
                "Preset NSWE {mask:04b} aplicado em {} células selecionadas.",
                result.changed_cells,
            ));
        }
    }

    fn apply_height(&mut self, requested_height: i32) {
        let targets = Self::edit_targets(&self.ui);
        if targets.is_empty() {
            self.ui.status = "Selecione uma célula antes de alterar a altura.".into();
            return;
        }
        match self.document.set_height(
            targets.iter().copied(),
            requested_height,
            format!("Altura {requested_height}"),
        ) {
            Ok(result) => {
                self.ui.height_input = i32::from(result.height);
                self.ui.height_input_address = Some(self.ui.selected);
                if result.changed_cells == 0 {
                    self.ui.status = if result.rejected_cells.is_empty() {
                        format!("As células ativas já estão na altura {}.", result.height)
                    } else {
                        result.rejected_cells.join(" | ")
                    };
                } else {
                    self.follow_floors(false);
                    self.after_edit(&format!(
                        "Altura {} aplicada: {} células{}.",
                        result.height,
                        result.changed_cells,
                        if result.promoted_blocks == 0 {
                            String::new()
                        } else {
                            format!(
                                ", {} bloco(s) Simple convertido(s) em Complex",
                                result.promoted_blocks
                            )
                        }
                    ));
                }
            }
            Err(error) => self.ui.status = format!("Altura inválida: {error}"),
        }
    }

    fn edit_targets(ui: &EditorUi) -> &[LayerAddress] {
        if ui.selection_hidden {
            &[]
        } else if ui.selection.is_empty() {
            std::slice::from_ref(&ui.selected)
        } else {
            &ui.selection
        }
    }

    pub(super) fn select_brush_area(&mut self, center: LayerAddress) {
        let selection = brush_area_selection(
            &self.document,
            center,
            self.ui.brush_width,
            self.ui.brush_height,
            self.ui.brush_anchor,
            self.ui.hide_fully_open_blocks,
        );
        if selection.is_empty() {
            self.ui.status = "O pincel não encontrou células editáveis nessa área.".into();
            return;
        }
        self.ui.selected = center;
        self.ui.visible_layer = center.layer;
        self.ui.selection = selection;
        self.ui.selection_hidden = false;
        self.ui.rectangle_start = None;
        self.ui.line_start = None;
        self.ui.height_input_address = None;
        self.ui.status = format!(
            "Área {} × {} ({}) selecionada: {} células.",
            self.ui.brush_width,
            self.ui.brush_height,
            self.ui.brush_anchor.label(),
            self.ui.selection.len(),
        );
        self.overlay_dirty = true;
    }

    pub(super) fn select_current_block_cells(&mut self) -> usize {
        let block_x = self.ui.selected.x / 8;
        let block_y = self.ui.selected.y / 8;
        let layer = self.ui.visible_layer;
        let selection = block_layer_selection(&self.document, block_x, block_y, layer);
        if selection.is_empty() {
            self.ui.status = format!(
                "O bloco {block_x},{block_y} não possui a camada L{layer} para selecionar."
            );
            return 0;
        }
        self.ui.selected = selection[0];
        self.ui.height_input_address = None;
        self.ui.selection = selection;
        self.ui.selection_hidden = false;
        self.ui.rectangle_start = None;
        self.ui.line_start = None;
        self.ui.status = format!(
            "Bloco {block_x},{block_y} expandido: {} células selecionadas na camada L{layer}. Escolha um preset de passabilidade para aplicar.",
            self.ui.selection.len()
        );
        self.overlay_dirty = true;
        self.ui.selection.len()
    }

    pub(super) fn sync_height_input(&mut self) {
        if self.ui.height_input_address == Some(self.ui.selected) {
            return;
        }
        if let Some(layer) = self.document.cell(self.ui.selected) {
            self.ui.height_input = i32::from(layer.height);
            self.ui.height_input_address = Some(self.ui.selected);
        } else {
            self.ui.height_input_address = None;
        }
    }

    pub(super) fn begin_picker(&mut self, kind: ProjectPicker) -> bool {
        if self.picker.is_some() || self.ui.pending_flavour.is_some() {
            return false;
        }
        self.picker = Some(kind);
        true
    }

    pub(super) fn finish_picker(&mut self, path: Option<PathBuf>) {
        let (Some(kind), Some(path)) = (self.picker.take(), path) else {
            return;
        };
        self.invalid_field = None;
        let field = match kind {
            ProjectPicker::Client => &mut self.ui.client_root,
            ProjectPicker::Geodata => &mut self.ui.open_path,
        };
        *field = path.display().to_string();
        self.ui.status = "Pronto para carregar o projeto.".into();
    }

    pub(super) fn resolve_flavour(&mut self, accept: bool) -> bool {
        let Some(pending) = self.ui.pending_flavour.take() else {
            return false;
        };
        if accept {
            self.ui.map_type = pending.available_type;
        } else {
            self.ui.status = format!("Abertura de {} cancelada.", pending.missing);
        }
        accept
    }

    pub(super) fn region(&self) -> Option<String> {
        let path = Path::new(self.ui.open_path.trim());
        let name = path.file_name()?.to_str()?.to_ascii_lowercase();
        if ![".l2j", ".l2g", "_conv.dat"]
            .iter()
            .any(|suffix| name.ends_with(suffix))
        {
            return None;
        }
        let region = editor::geodata_region(path)?;
        let (x, y) = region.split_once('_')?;
        let valid = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
        (valid(x) && valid(y)).then_some(region)
    }

    /// Unreal package that backs the selected geodata for the current map type.
    pub(super) fn map_package(&self) -> Option<String> {
        self.region()
            .map(|region| self.ui.map_type.package_name(&region))
    }

    fn save_opened_file(&mut self) {
        if !self.loaded {
            self.ui.status = "Carregue um projeto antes de salvar.".into();
            return;
        }
        match self.document.save_opened() {
            Ok(summary) => {
                let file_name = summary
                    .path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("geodata.l2j");
                self.ui.status = format!(
                    "Salvo com sucesso: {file_name}\n{} blocos, {} conversões, {} células, {} direções | {} bytes",
                    summary.changed_blocks,
                    summary.conversion_blocks,
                    summary.changed_cells,
                    summary.changed_directions,
                    summary.bytes,
                );
            }
            Err(error) => self.ui.status = format!("Falha ao salvar: {error}"),
        }
    }

    fn follow_floors(&mut self, undo: bool) {
        self.document.follow_floor(&mut self.ui.selected, undo);
        for address in &mut self.ui.selection {
            self.document.follow_floor(address, undo);
        }
        self.ui.visible_layer = self.ui.selected.layer;
    }

    fn after_edit(&mut self, status: &str) {
        self.ui.status = status.into();
        self.ui.height_input_address = None;
        self.overlay_dirty = true;
    }

    pub(super) fn clear_active_selection(&mut self) {
        if self.ui.selection_hidden || !self.loaded {
            return;
        }
        self.ui.selection_hidden = true;
        self.ui.selection.clear();
        self.ui.rectangle_start = None;
        self.ui.line_start = None;
        self.ui.pending_plain_selection = false;
        self.overlay_dirty = true;
        self.ui.status = "Seleção removida.".into();
    }

    pub(super) fn begin_selection(&mut self, hit: Option<LayerAddress>, shift: bool, ctrl: bool) {
        self.ui.pending_plain_selection = !shift && !ctrl || hit.is_some();
        self.ui.rectangle_start = if shift && !ctrl { hit } else { None };
        self.pending_line = if ctrl { hit } else { None };
    }
    pub(super) fn finish_selection(&mut self, hit: Option<LayerAddress>) {
        if !std::mem::take(&mut self.ui.pending_plain_selection) {
            return;
        }
        let start = self.ui.rectangle_start.take();
        let line = self.pending_line.take();
        let Some(cell) = hit else {
            return;
        };
        if let Some(cell) = line {
            self.select_line_endpoint(cell);
            return;
        }
        self.ui.line_start = None;
        match start {
            Some(first) if first == cell => self.toggle_selection(cell),
            Some(first) => self.select_rectangle(first, cell),
            None => self.select_brush_area(cell),
        }
    }
    pub(super) fn select_rectangle(&mut self, start: LayerAddress, end: LayerAddress) {
        const MAX_SELECTION: usize = 65_536;
        let (min_x, max_x) = (start.x.min(end.x), start.x.max(end.x));
        let (min_y, max_y) = (start.y.min(end.y), start.y.max(end.y));
        let mut selection = std::mem::take(&mut self.ui.selection);
        if selection.is_empty() && !self.ui.selection_hidden {
            selection.push(self.ui.selected);
        }
        self.ui.selection_hidden = false;
        let mut selected_cells = selection
            .iter()
            .map(|cell| (cell.x, cell.y, cell.layer))
            .collect::<HashSet<_>>();
        let mut limited = false;
        'rows: for x in min_x..=max_x {
            for y in min_y..=max_y {
                if let Some(count) = self.document.layer_count(x, y) {
                    let cell = LayerAddress::new(x, y, end.layer.min(count.saturating_sub(1)));
                    if selected_cells.insert((cell.x, cell.y, cell.layer)) {
                        if selection.len() == MAX_SELECTION {
                            limited = true;
                            break 'rows;
                        }
                        selection.push(cell);
                    }
                }
            }
        }
        self.ui.selected = end;
        self.ui.visible_layer = end.layer;
        self.ui.selection = selection;
        self.ui.status = if limited {
            format!(
                "Seleção limitada a 65.536 células ({} selecionadas).",
                self.ui.selection.len()
            )
        } else {
            format!("{} células selecionadas.", self.ui.selection.len())
        };
        self.overlay_dirty = true;
    }

    pub(super) fn toggle_selection(&mut self, cell: LayerAddress) {
        if self.ui.selection_hidden {
            self.ui.selection.clear();
            self.ui.selection_hidden = false;
        } else if self.ui.selection.is_empty() {
            self.ui.selection.push(self.ui.selected);
        }
        self.ui.selected = cell;
        self.ui.visible_layer = cell.layer;
        if let Some(index) = self.ui.selection.iter().position(|entry| *entry == cell) {
            if self.ui.selection.len() > 1 {
                self.ui.selection.remove(index);
            }
        } else {
            self.ui.selection.push(cell);
        }
        self.ui.status = format!("{} células selecionadas.", self.ui.selection.len());
        self.overlay_dirty = true;
    }

    pub(super) fn select_line_endpoint(&mut self, cell: LayerAddress) {
        self.ui.selection_hidden = false;
        let Some(start) = self.ui.line_start.take() else {
            self.ui.line_start = Some(cell);
            self.ui.selected = cell;
            self.ui.visible_layer = cell.layer;
            self.ui.selection = vec![cell];
            self.ui.status = format!(
                "Início da linha: Geo {},{}. Com Ctrl pressionado, clique no fim.",
                cell.x, cell.y
            );
            self.overlay_dirty = true;
            return;
        };

        // A straight Bresenham range is a useful fallback, but authored
        // walkable strips commonly bend around scenery or climb a short
        // stair. Prefer the connected strip that has the same visual NSWE
        // class as both endpoints; it still stays in a bounded area around
        // the requested range so it cannot wander through the whole map.
        let (selection, followed_strip) = flexible_line_selection(&self.document, start, cell)
            .map(|selection| (selection, true))
            .unwrap_or_else(|| (straight_line_selection(&self.document, start, cell), false));
        self.ui.selection_hidden = false;
        self.ui.selected = cell;
        self.ui.visible_layer = cell.layer;
        self.ui.selection = selection;
        self.ui.status = format!(
            "{}: Geo {},{} → {},{} ({} células).",
            if followed_strip {
                "Faixa contínua selecionada"
            } else {
                "Linha direta selecionada"
            },
            start.x,
            start.y,
            cell.x,
            cell.y,
            self.ui.selection.len()
        );
        self.overlay_dirty = true;
    }
}
