use crate::ffi::{guard, upcall};
use crate::renderer::NativeRenderer;
use std::ffi::{CString, c_char};
use std::mem::{self, ManuallyDrop};
use std::sync::Arc;
use std::{panic, ptr, slice};
use tessera::encode::{self, Bounds};
use tessera::resource::ResourceId;
use tessera::resource::model::DisplayContext;
use tessera::scene::{Camera, FlatResolution, Framing, RenderError, RenderOptions, Renderer};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

#[repr(C)]
pub struct RenderRequest {
    /// `namespace:path` in utf-8
    id: *const u8,
    id_len: usize,
    /// Blockstate props or `null` for items and models
    props: *const u8,
    props_len: usize,
    width: u32,
    height: u32,
    margin: f32,
    cam_yaw: f32,
    cam_pitch: f32,
    cam_roll: f32,
    cam_zoom: f32,
    cam_target_x: f32,
    cam_target_y: f32,
    cam_target_z: f32,
    kind: u8,
    framing: u8,
    encode: u8,
    /// Only read for items
    flat: u8,
    /// 0 = Gui, 1 = Display, 2 = Custom
    camera: u8,
    /// Only read when camera == CAMERA_DISPLAY
    display_context: u8,
}

const KIND_ITEM: u8 = 0;
const KIND_MODEL: u8 = 1;
const KIND_BLOCK_STATE: u8 = 2;
const FRAMING_GUI: u8 = 0;
const FRAMING_FIT: u8 = 1;
const FLAT_REQUESTED: u8 = 0;
const FLAT_NATIVE: u8 = 1;
const CAMERA_GUI: u8 = 0;
const CAMERA_DISPLAY: u8 = 1;
const CAMERA_CUSTOM: u8 = 2;

enum Request {
    Item { id: ResourceId, flat: FlatResolution },
    Model(ResourceId),
    BlockState { id: ResourceId, props: String },
}

struct OutputOptions {
    render: RenderOptions,
    encode: bool,
}

const STATUS_OK: i32 = 0;
const STATUS_EMPTY: i32 = 1;
const STATUS_INVALID_REQUEST: i32 = 2;
const STATUS_NO_VARIANT: i32 = 3;
const STATUS_NOT_PRIMED: i32 = 4;

/// Called once per request, always from the thread that called [`tessera_render_v2`]. On [`STATUS_OK`] the
/// callee takes ownership of `image` and must release it exactly once with [`tessera_free_buffer`]
type ResultFn = unsafe extern "C" fn(
    index: usize,
    status: i32,
    image: *mut u8,
    image_len: usize,
    image_capacity: usize,
    width: u32,
    height: u32,
    bounds: *const Bounds,
    error: *const c_char,
) -> i32;

struct Failure {
    status: i32,
    message: String,
}

impl Failure {
    fn invalid_request(message: String) -> Self {
        Self { status: STATUS_INVALID_REQUEST, message }
    }
}

impl From<RenderError> for Failure {
    fn from(err: RenderError) -> Self {
        let status = match err {
            RenderError::NoGeometry(_) => STATUS_EMPTY,
            RenderError::NoVariant(..) => STATUS_NO_VARIANT,
            RenderError::NotPrimed(_) => STATUS_NOT_PRIMED,
        };
        Self { status, message: err.to_string() }
    }
}

impl RenderRequest {
    unsafe fn decode(&self) -> Result<(Request, OutputOptions), String> {
        if self.width == 0 || self.height == 0 {
            return Err("Render dimensions must be positive".to_string());
        }
        if (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .is_none_or(|bytes| bytes > isize::MAX as usize)
        {
            return Err(format!(
                "Render dimensions overflow buffer size: {}x{}",
                self.width, self.height
            ));
        }
        // SAFETY: JVM passes a live segment of len bytes. Arena::allocateFrom encodes to utf-8
        let id: ResourceId = unsafe { str::from_utf8_unchecked(slice::from_raw_parts(self.id, self.id_len)) }
            .parse()
            .map_err(|err| format!("{err}"))?;
        let encode = self.encode != 0;
        let framing = match self.framing {
            FRAMING_GUI => Framing::Gui,
            FRAMING_FIT => {
                if !self.margin.is_finite() || self.margin >= 0.5 {
                    return Err(format!("Fit margin must be finite and below 0.5: {}", self.margin));
                }
                Framing::Fit { margin: self.margin }
            }
            _ => return Err(format!("Invalid framing value: {}", self.framing)),
        };
        let camera = match self.camera {
            CAMERA_GUI => Camera::Gui,
            CAMERA_DISPLAY => {
                let ctx = DisplayContext::from_u8(self.display_context)
                    .ok_or_else(|| format!("Invalid display context value: {}", self.display_context))?;
                Camera::Display(ctx)
            }
            CAMERA_CUSTOM => {
                if !self.cam_zoom.is_finite() || self.cam_zoom <= 0.0 {
                    return Err(format!("Camera zoom must be finite and positive: {}", self.cam_zoom));
                }
                if !self.cam_yaw.is_finite()
                    || !self.cam_pitch.is_finite()
                    || !self.cam_roll.is_finite()
                    || !self.cam_target_x.is_finite()
                    || !self.cam_target_y.is_finite()
                    || !self.cam_target_z.is_finite()
                {
                    return Err("Camera parameters must be finite".to_string());
                }
                Camera::custom(self.cam_yaw, self.cam_pitch, self.cam_roll, self.cam_zoom)
                    .with_target([self.cam_target_x, self.cam_target_y, self.cam_target_z])
            }
            _ => return Err(format!("Invalid camera value: {}", self.camera)),
        };
        let request = match self.kind {
            KIND_ITEM => {
                let flat = match self.flat {
                    FLAT_REQUESTED => FlatResolution::Requested,
                    FLAT_NATIVE => FlatResolution::Native,
                    _ => return Err(format!("Invalid flat resolution value: {}", self.flat)),
                };
                Request::Item { id, flat }
            }
            KIND_MODEL => Request::Model(id),
            KIND_BLOCK_STATE => {
                let props = if self.props.is_null() {
                    String::new()
                } else {
                    // SAFETY: JVM passes a live segment of len bytes. Arena::allocateFrom encodes to utf-8
                    unsafe { str::from_utf8_unchecked(slice::from_raw_parts(self.props, self.props_len)) }.to_string()
                };
                Request::BlockState { id, props }
            }
            _ => return Err(format!("Invalid request kind: {}", self.kind)),
        };

        let render = RenderOptions::dimensions(self.width, self.height)
            .camera(camera)
            .framing(framing);
        Ok((request, OutputOptions { render, encode }))
    }
}

/// Upper bound on requests per task. Batching keeps task spawn and completion overhead off per-request path
const MAX_CHUNK: usize = 8;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_render_v2(
    renderer: *const NativeRenderer,
    requests: *const RenderRequest,
    count: usize,
    on_result: ResultFn,
) -> i32 {
    struct Rendered {
        data: Vec<u8>,
        width: u32,
        height: u32,
        bounds: Option<Bounds>,
    }

    type Outcome = (usize, Result<Rendered, Failure>);

    async fn render(renderer: &Renderer, index: usize, req: Request, options: OutputOptions) -> Outcome {
        let OutputOptions { render, encode: wants_encode } = options;
        let image = match req {
            Request::Item { id, flat } => renderer.render_item(&id, render, flat).await,
            Request::Model(id) => renderer.render_model(&id, render).await,
            Request::BlockState { id, props } => renderer.render_blockstate(&id, &props, render).await,
        };

        let image = match image {
            Ok(img) => img,
            Err(err) => return (index, Err(Failure::from(err))),
        };

        let (width, height) = image.dimensions();
        let (data, bounds) = if wants_encode {
            encode::png::encode_with_bounds(&image)
        } else {
            let bounds = encode::find_bounds(&image);
            (image.into_raw(), bounds)
        };

        (index, Ok(Rendered { data, width, height, bounds }))
    }

    fn deliver(on_result: ResultFn, index: usize, result: Result<Rendered, Failure>) -> i32 {
        // SAFETY: stub lives in the jvm renderer arena which is valid during this run
        match result {
            Ok(Rendered { data, width, height, bounds }) => {
                let bounds = bounds.as_ref().map_or(ptr::null(), ptr::from_ref);
                // jvm owns the buffer from here on and releases it through tessera_free_buffer
                let mut data = ManuallyDrop::new(data);
                upcall(|| unsafe {
                    on_result(
                        index,
                        STATUS_OK,
                        data.as_mut_ptr(),
                        data.len(),
                        data.capacity(),
                        width,
                        height,
                        bounds,
                        ptr::null(),
                    )
                })
            }
            Err(Failure { status: STATUS_EMPTY, .. }) => {
                upcall(|| unsafe { on_result(index, STATUS_EMPTY, ptr::null_mut(), 0, 0, 0, 0, ptr::null(), ptr::null()) })
            }
            Err(Failure { status, message }) => {
                let msg = CString::new(message.replace('\0', "\\0")).expect("\\0 was just replaced");
                upcall(|| unsafe { on_result(index, status, ptr::null_mut(), 0, 0, 0, 0, ptr::null(), msg.as_ptr()) })
            }
        }
    }

    guard(-1, || {
        // SAFETY: the renderer came from tessera_create_renderer and the JVM keeps it alive for the call
        let renderer = unsafe { &*renderer };
        // SAFETY: Java passes an arena array of count requests that stays alive for this call
        let requests = unsafe { slice::from_raw_parts(requests, count) };

        let workers = renderer.runtime.metrics().num_workers();
        let chunk_size = (count / (workers * 4)).clamp(1, MAX_CHUNK);

        renderer.runtime.block_on(async {
            // results stream through the channel so they can be delivered while later chunks render.
            let (tx, mut rx) = mpsc::unbounded_channel::<Outcome>();
            let mut tasks = JoinSet::new();
            let mut spawn = |chunk: Vec<(usize, Request, OutputOptions)>| {
                let renderer = Arc::clone(&renderer.inner);
                let tx = tx.clone();
                tasks.spawn(async move {
                    for (index, req, options) in chunk {
                        // the receiver is only gone once the caller aborted the batch
                        if tx.send(render(&renderer, index, req, options).await).is_err() {
                            return;
                        }
                    }
                });
            };

            let mut chunk = Vec::with_capacity(chunk_size);
            for (index, req) in requests.iter().enumerate() {
                // SAFETY: JVM passes strings encoded to utf-8 via Arena::allocateFrom
                match unsafe { req.decode() } {
                    Ok((req, options)) => {
                        chunk.push((index, req, options));
                        if chunk.len() == chunk_size {
                            spawn(mem::replace(&mut chunk, Vec::with_capacity(chunk_size)));
                        }
                    }
                    Err(msg) => {
                        if deliver(on_result, index, Err(Failure::invalid_request(msg))) != 0 {
                            return 1;
                        }
                    }
                }
            }
            if !chunk.is_empty() {
                spawn(chunk);
            }
            drop(spawn);
            // the channel closes once every task has finished or panicked
            drop(tx);

            while let Some((index, res)) = rx.recv().await {
                if deliver(on_result, index, res) != 0 {
                    return 1; // drops tasks and aborts whatever is left
                }
            }
            while let Some(joined) = tasks.join_next().await {
                if let Err(err) = joined {
                    panic::resume_unwind(err.into_panic());
                }
            }
            0
        })
    })
}

/// Frees a buffer handed to the JVM by [`tessera_render_v2`]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tessera_free_buffer(ptr: *mut u8, capacity: usize) {
    // SAFETY: ptr and capacity come from a Vec<u8> that deliver gave up, and the JVM frees each buffer once
    drop(unsafe { Vec::from_raw_parts(ptr, 0, capacity) });
}
