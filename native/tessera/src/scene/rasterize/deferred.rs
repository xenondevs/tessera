use super::Canvas;

/// Alpha == 1 marker written during opaque pass for deferred screen-space shaders.
const DEFERRED_TAG: u32 = 0x0100_0000;

/// Screen-space shader resolved once per visible pixel after opaque/cutout passes.
pub(crate) trait DeferredShader {
    fn resolve(&self, out: &mut Canvas, tag: u32, bounds: [u32; 4]);
}

struct Entry<'a> {
    key: *const (),
    shader: &'a dyn DeferredShader,
    tag: u32,
    bounds: [u32; 4],
}

pub(super) struct DeferredQueue<'a> {
    entries: Vec<Entry<'a>>,
}

impl<'a> DeferredQueue<'a> {
    pub(super) fn new() -> Self {
        Self { entries: Vec::new() }
    }

    pub(super) fn register<S: DeferredShader>(
        &mut self,
        shader: &'a S,
        (min_x, min_y, max_x, max_y): (i32, i32, i32, i32),
    ) -> u32 {
        let key = (shader as *const S).cast::<()>();
        let bounds = [min_x as u32, min_y as u32, max_x as u32, max_y as u32];
        if let Some(entry) = self.entries.iter_mut().find(|e| e.key == key) {
            entry.bounds[0] = entry.bounds[0].min(bounds[0]);
            entry.bounds[1] = entry.bounds[1].min(bounds[1]);
            entry.bounds[2] = entry.bounds[2].max(bounds[2]);
            entry.bounds[3] = entry.bounds[3].max(bounds[3]);
            return entry.tag;
        }
        let tag = DEFERRED_TAG | (self.entries.len() as u32);
        self.entries.push(Entry { key, shader, tag, bounds });
        tag
    }

    pub(super) fn resolve(&self, out: &mut Canvas) {
        for entry in &self.entries {
            entry.shader.resolve(out, entry.tag, entry.bounds);
        }
    }
}

/// Scans `bounds` for contiguous runs equal to `tag` and invokes
/// `shade(slice, start_x, y)` on each run.
#[inline(always)]
pub(crate) fn resolve_tagged_spans(
    out: &mut Canvas,
    tag: u32,
    [min_x, min_y, max_x, max_y]: [u32; 4],
    mut shade: impl FnMut(&mut [u32], u32, u32),
) {
    if min_x >= max_x || min_y >= max_y {
        return;
    }
    let (x_start, x_end) = (min_x as usize, max_x as usize);
    let width = out.width as usize;
    for y in min_y..max_y {
        let row = &mut out.color[y as usize * width..(y as usize + 1) * width];
        let mut x = x_start;
        while x < x_end {
            if row[x] == tag {
                let start = x;
                x += 1;
                while x < x_end && row[x] == tag {
                    x += 1;
                }
                shade(&mut row[start..x], start as u32, y);
            } else {
                x += 1;
            }
        }
    }
}
