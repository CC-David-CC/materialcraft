use crate::commands::{CommandSpec, bad, boolp, has_graph, point, strp, u64p};
use crate::graph_cmds::nodes_rect;
use crate::{AnnotationSelection, Result, Session, cmd};
use materialcraft_core::Frame;
use serde_json::{Value as J, json};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "graph.frame.add",
            "Add Frame",
            [],
            None,
            "{title?, titleVisible?, description?, rect? [x, y, w, h], color? [r,g,b,a]} around the selection when no rect",
            has_graph,
            frame_add
        ),
        cmd!("graph.frame.edit", "Edit frame", [], None, "{id, title?, titleVisible?, description?, rect?, color?}", has_graph, frame_edit),
        cmd!("graph.frame.delete", "Delete frame", [], None, "{id}", has_graph, frame_delete),
        cmd!("graph.frame.move", "Move frame and contents", [], None, "{id, by: [dx, dy], snapToGrid?}", has_graph, frame_move),
    ]
}

fn rect_of(parameters: &J) -> Option<[f32; 4]> {
    let values = parameters.get("rect")?.as_array()?;
    let [x, y, width, height] = values.as_slice() else { return None };
    let [x, y, width, height] = [x.as_f64()? as f32, y.as_f64()? as f32, width.as_f64()? as f32, height.as_f64()? as f32];
    let (width, height) = (width.max(10.0), height.max(10.0));
    ((x + width).is_finite() && (y + height).is_finite()).then_some([x, y, width, height])
}

fn color_of(command: &str, parameters: &J) -> Result<Option<[f32; 4]>> {
    parameters
        .get("color")
        .filter(|color| !color.is_null())
        .map(|color| materialcraft_core::parse_color(color).ok_or_else(|| bad(command, "invalid `color`")))
        .transpose()
}

/// The colour of a new frame without one given: a light, translucent colour whose hue follows the frame's id, so
/// neighbouring frames differ. Ids step the hue by the golden ratio, which spreads consecutive frames apart.
fn frame_color(id: u64) -> [f32; 4] {
    const GOLDEN_RATIO_FRACTION: f64 = 0.618_033_988_75;
    const FRAME_OPACITY: f32 = 0.251;

    let hue = ((id as f64 * GOLDEN_RATIO_FRACTION).fract() * 6.0) as f32;
    let (saturation, value) = (0.9_f32, 1.0_f32);
    let chroma = value * saturation;
    let x = chroma * (1.0 - (hue % 2.0 - 1.0).abs());
    let [r, g, b] = match hue as u32 {
        0 => [chroma, x, 0.0],
        1 => [x, chroma, 0.0],
        2 => [0.0, chroma, x],
        3 => [0.0, x, chroma],
        4 => [x, 0.0, chroma],
        _ => [chroma, 0.0, x],
    }
    .map(|channel| materialcraft_core::srgb_to_linear(channel + value - chroma));

    [r, g, b, FRAME_OPACITY]
}

fn frame_add(session: &mut Session, parameters: &J) -> Result<J> {
    let target = crate::AnnotationTarget::resolve(session, parameters)?;
    let rect = match rect_of(parameters) {
        Some(rect) => rect,
        None => nodes_rect(session, &session.selection)
            .map(|rect| [rect[0] - 24.0, rect[1] - 44.0, rect[2] + 48.0, rect[3] + 68.0])
            .unwrap_or([0.0, 0.0, 400.0, 260.0]),
    };

    let title = strp(parameters, "title").unwrap_or("Frame").to_string();
    let color = color_of("graph.frame.add", parameters)?;
    let title_visible = boolp(parameters, "titleVisible").unwrap_or(true);
    let description = strp(parameters, "description").unwrap_or("").to_string();

    session.edit("Add frame", |session| {
        let mut items = target.items(session)?;
        let id = target.next_id(session, &items)?;
        let color = color.unwrap_or_else(|| frame_color(id));
        items.frames.push(Frame { id, title, title_visible, description, rect, color });
        target.replace(session, items)?;
        session.annotation_target = target;
        session.selection.clear();
        session.annotation_selection = Some(AnnotationSelection::Frame(id));
        Ok(json!({"id": id}))
    })
}

fn frame_edit(session: &mut Session, parameters: &J) -> Result<J> {
    let target = crate::AnnotationTarget::resolve(session, parameters)?;
    let id = u64p(parameters, "id").ok_or_else(|| bad("graph.frame.edit", "`id` is required"))?;
    let color = color_of("graph.frame.edit", parameters)?;

    session.edit_merged(&format!("frame:{target:?}:{id}"), "Edit frame", |session| {
        let mut items = target.items(session)?;
        let frame = items.frames.iter_mut().find(|frame| frame.id == id).ok_or_else(|| bad("graph.frame.edit", format!("no frame {id}")))?;
        if let Some(text) = strp(parameters, "title") {
            frame.title = text.into();
        }
        if let Some(visible) = boolp(parameters, "titleVisible") {
            frame.title_visible = visible;
        }
        if let Some(text) = strp(parameters, "description") {
            frame.description = text.into();
        }
        if let Some(rect) = rect_of(parameters) {
            frame.rect = rect;
        }
        if let Some(color) = color {
            frame.color = color;
        }

        target.replace(session, items)?;
        Ok(J::Null)
    })
}

fn frame_delete(session: &mut Session, parameters: &J) -> Result<J> {
    let target = crate::AnnotationTarget::resolve(session, parameters)?;
    let id = u64p(parameters, "id").ok_or_else(|| bad("graph.frame.delete", "`id` is required"))?;

    session.edit("Delete frame", |session| {
        let mut items = target.items(session)?;
        let previous_count = items.frames.len();
        items.frames.retain(|frame| frame.id != id);
        if previous_count == items.frames.len() {
            return Err(bad("graph.frame.delete", format!("no frame {id}")));
        }

        target.replace(session, items)?;
        Ok(J::Null)
    })
}

fn frame_move(session: &mut Session, parameters: &J) -> Result<J> {
    let target = crate::AnnotationTarget::resolve(session, parameters)?;
    let id = u64p(parameters, "id").ok_or_else(|| bad("graph.frame.move", "`id` is required"))?;
    let offset = point(parameters, "by").ok_or_else(|| bad("graph.frame.move", "`by` is required"))?;
    let offset = crate::graph_grid::snap_position(offset, session.snap_grid(boolp(parameters, "snapToGrid").unwrap_or(false)));
    let items = target.items(session)?;
    let frame = items.frames.iter().find(|frame| frame.id == id).ok_or_else(|| bad("graph.frame.move", "frame does not exist"))?;
    let contents = target.capture_frame(session, frame)?;

    session.edit("Move frame and contents", |session| {
        target.move_contents(session, &contents, offset)?;

        Ok(J::Null)
    })
}

#[cfg(test)]
mod tests {
    use super::frame_color;

    #[test]
    fn new_frames_get_translucent_colours_that_differ_from_their_neighbours() {
        let colours: Vec<[f32; 4]> = (1..=6).map(frame_color).collect();

        assert!(colours.iter().all(|colour| colour[3] > 0.0 && colour[3] < 0.5), "translucent");
        assert!(colours.windows(2).all(|pair| pair[0] != pair[1]), "consecutive frames differ");
        assert!(colours.iter().all(|colour| colour[..3].iter().all(|channel| (0.0..=1.0).contains(channel))), "in range");
    }
}
