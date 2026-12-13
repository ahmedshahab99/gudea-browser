//! Canvas 2D recording subset driven through real JavaScript: the
//! `width`/`height` reflected attributes (default 300×150),
//! `getContext('2d')` identity / non-`'2d'` `null`, `fillStyle` /
//! `strokeStyle` / `lineWidth` serialization and invalid-value rejection,
//! `save`/`restore` of the drawing state, and the recorded painting
//! operations (`fillRect`, `clearRect`, `fill`, `stroke`, `putImageData`)
//! exposed through the `Runtime::canvas_ops_for_test` test seam. Raster
//! replay through `Runtime::canvas_rgba_for_test` is asserted pixel-exactly
//! for rectangles, polylines (stroked with the documented DDA model and
//! filled with the even-odd scanline rule), affine transforms and linear
//! gradients.

use gudea_dom::NodeId;
use gudea_javascript::Value;
use gudea_webapi::{CanvasOp, CanvasPaintStyle, CanvasSubpath, CanvasTransform, Runtime};

fn fixture() -> Runtime {
    let rt = Runtime::new();
    {
        let mut doc = rt.document_mut();
        let root = doc.root();
        let html = doc.create_element("html");
        doc.append_child(root, html).unwrap();
        let body = doc.create_element("body");
        doc.append_child(html, body).unwrap();
        let canvas = doc.create_element("canvas");
        doc.set_attribute(canvas, "id", "c").unwrap();
        doc.append_child(body, canvas).unwrap();
        let plain = doc.create_element("div");
        doc.set_attribute(plain, "id", "plain").unwrap();
        doc.append_child(body, plain).unwrap();
    }
    rt
}

fn eval(rt: &mut Runtime, src: &str) -> Value {
    rt.eval(src).unwrap_or_else(|e| panic!("eval failed: {e}"))
}

fn debug(rt: &mut Runtime, src: &str) -> String {
    eval(rt, src).to_debug_string()
}

fn by_id(rt: &Runtime, id: &str) -> NodeId {
    let doc = rt.document();
    doc.walk(doc.root())
        .find(|&node| doc.attribute(node, "id") == Some(id))
        .unwrap_or_else(|| panic!("no element with id {id}"))
}

// ---------------------------------------------------------------------------
// width / height reflected attributes
// ---------------------------------------------------------------------------

#[test]
fn canvas_default_size_is_300_by_150() {
    let mut rt = fixture();
    assert_eq!(debug(&mut rt, "document.getElementById('c').width"), "300");
    assert_eq!(debug(&mut rt, "document.getElementById('c').height"), "150");
}

#[test]
fn canvas_width_height_setters_reflect_and_persist() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 640; c.height = 480",
    );
    assert_eq!(debug(&mut rt, "document.getElementById('c').width"), "640");
    assert_eq!(debug(&mut rt, "document.getElementById('c').height"), "480");
    // The setters write the content attributes (spec reflection), so the
    // host document sees them and setAttribute interoperates.
    let doc = rt.document();
    let id = by_id(&rt, "c");
    assert_eq!(doc.attribute(id, "width"), Some("640"));
    assert_eq!(doc.attribute(id, "height"), Some("480"));
    drop(doc);
    eval(
        &mut rt,
        "document.getElementById('c').setAttribute('width', '50')",
    );
    assert_eq!(debug(&mut rt, "document.getElementById('c').width"), "50");
}

#[test]
fn canvas_dimension_setter_converts_like_webidl_unsigned_long() {
    let mut rt = fixture();
    // Fractional values truncate, negative values wrap modulo 2^32 before
    // the canvas maximum clamps them, and NaN becomes 0.
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 123.9",
    );
    assert_eq!(debug(&mut rt, "c.width"), "123");
    eval(&mut rt, "c.width = -1");
    assert_eq!(debug(&mut rt, "c.width"), "32767");
    eval(&mut rt, "c.width = NaN");
    assert_eq!(debug(&mut rt, "c.width"), "0");
}

#[test]
fn canvas_created_via_create_element_gets_the_same_members() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.createElement('canvas').width"),
        "300"
    );
    assert_eq!(
        debug(&mut rt, "document.createElement('canvas').height"),
        "150"
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.createElement('CANVAS').getContext('2d') !== null"
        ),
        "true"
    );
}

// ---------------------------------------------------------------------------
// getContext
// ---------------------------------------------------------------------------

#[test]
fn canvas_getcontext_2d_is_stable_and_identical() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "var c = document.getElementById('c'); \
             c.getContext('2d') === c.getContext('2d')"
        ),
        "true"
    );
}

#[test]
fn canvas_getcontext_non_2d_modes_return_null() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementById('c').getContext('webgl')"),
        "null"
    );
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('c').getContext('bitmaprenderer')"
        ),
        "null"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('c').getContext('2D')"),
        "null"
    );
    assert_eq!(
        debug(&mut rt, "document.getElementById('c').getContext()"),
        "null"
    );
    // A failed mode lookup must not poison the later '2d' call.
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('c').getContext('2d') !== null"
        ),
        "true"
    );
}

#[test]
fn non_canvas_elements_have_no_canvas_context_and_inert_dimensions() {
    let mut rt = fixture();
    assert_eq!(
        debug(&mut rt, "document.getElementById('plain').getContext('2d')"),
        "null"
    );
    // Documented divergence: width/height exist on every element here.
    // Reads return the defaults; writes are ignored rather than stored.
    assert_eq!(
        debug(&mut rt, "document.getElementById('plain').width"),
        "300"
    );
    eval(&mut rt, "document.getElementById('plain').width = 42");
    assert_eq!(
        debug(&mut rt, "document.getElementById('plain').width"),
        "300"
    );
    let doc = rt.document();
    assert_eq!(doc.attribute(by_id(&rt, "plain"), "width"), None);
}

#[test]
fn canvas_contexts_are_per_element() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var a = document.createElement('canvas'); \
         var b = document.createElement('canvas'); \
         a.getContext('2d').fillStyle = '#ff0000'",
    );
    assert_eq!(
        debug(&mut rt, "a.getContext('2d').fillStyle"),
        "\"#ff0000\""
    );
    assert_eq!(
        debug(&mut rt, "b.getContext('2d').fillStyle"),
        "\"#000000\""
    );
    assert_eq!(
        debug(&mut rt, "a.getContext('2d') === b.getContext('2d')"),
        "false"
    );
}

// ---------------------------------------------------------------------------
// fillStyle
// ---------------------------------------------------------------------------

#[test]
fn canvas_fillstyle_initial_value_is_black() {
    let mut rt = fixture();
    // HTML spec: the initial value of fillStyle is `#000000`.
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('c').getContext('2d').fillStyle"
        ),
        "\"#000000\""
    );
}

#[test]
fn canvas_fillstyle_hex_serializes_to_lowercase_rrggbb() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillStyle = '#F00'",
    );
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#ff0000\"");
    eval(&mut rt, "ctx.fillStyle = '#00FF00'");
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#00ff00\"");
    eval(&mut rt, "ctx.fillStyle = '  #123456  '");
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#123456\"");
}

#[test]
fn canvas_fillstyle_named_and_functional_colors_are_kept_verbatim() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillStyle = 'red'",
    );
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"red\"");
    eval(&mut rt, "ctx.fillStyle = 'rgb(1, 2, 3)'");
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"rgb(1, 2, 3)\"");
}

#[test]
fn canvas_fillstyle_invalid_values_are_ignored() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillStyle = '#123456'",
    );
    // Unparsable assignments are ignored (previous value kept), per spec.
    for bad in ["'not-a-color'", "'#12'", "'#gggggg'", "''", "'inherit'"] {
        eval(&mut rt, &format!("ctx.fillStyle = {bad}"));
        assert_eq!(
            debug(&mut rt, "ctx.fillStyle"),
            "\"#123456\"",
            "assignment {bad} must be ignored"
        );
    }
}

// ---------------------------------------------------------------------------
// Recorded operations (the canvas_ops_for_test seam)
// ---------------------------------------------------------------------------

#[test]
fn canvas_fillrect_records_args_and_fillstyle_at_call_time() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillStyle = '#ff0000'; ctx.fillRect(10, 20, 30, 40); \
         ctx.fillStyle = '#00ff00'; ctx.fillRect(1.5, 2.5, 3, 4)",
    );
    assert_eq!(
        rt.canvas_ops_for_test(by_id(&rt, "c")),
        vec![
            CanvasOp::FillRect {
                x: 10.0,
                y: 20.0,
                width: 30.0,
                height: 40.0,
                fill_style: CanvasPaintStyle::Color("#ff0000".to_string()),
                transform: CanvasTransform::identity(),
            },
            CanvasOp::FillRect {
                x: 1.5,
                y: 2.5,
                width: 3.0,
                height: 4.0,
                fill_style: CanvasPaintStyle::Color("#00ff00".to_string()),
                transform: CanvasTransform::identity(),
            },
        ]
    );
}

#[test]
fn canvas_clearrect_records_args() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.clearRect(5, 6, 7, 8)",
    );
    assert_eq!(
        rt.canvas_ops_for_test(by_id(&rt, "c")),
        vec![CanvasOp::ClearRect {
            x: 5.0,
            y: 6.0,
            width: 7.0,
            height: 8.0,
            transform: CanvasTransform::identity(),
        }]
    );
}

#[test]
fn canvas_missing_and_nan_rect_args_read_as_zero() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillRect(); ctx.clearRect(NaN, 1, 2, 3)",
    );
    assert_eq!(
        rt.canvas_ops_for_test(by_id(&rt, "c")),
        vec![
            CanvasOp::FillRect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
                fill_style: CanvasPaintStyle::Color("#000000".to_string()),
                transform: CanvasTransform::identity(),
            },
            CanvasOp::ClearRect {
                x: 0.0,
                y: 1.0,
                width: 2.0,
                height: 3.0,
                transform: CanvasTransform::identity(),
            },
        ]
    );
}

#[test]
fn canvas_save_restore_brackets_fillstyle_changes() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillStyle = '#111111'; ctx.save(); \
         ctx.fillStyle = '#222222'; ctx.restore()",
    );
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#111111\"");
    assert_eq!(
        rt.canvas_ops_for_test(by_id(&rt, "c")),
        vec![CanvasOp::Save, CanvasOp::Restore]
    );
}

#[test]
fn canvas_restore_on_empty_stack_is_a_noop_and_nested_saves_unwind() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.restore(); \
         ctx.fillStyle = '#aaaaaa'; ctx.save(); \
         ctx.fillStyle = '#bbbbbb'; ctx.save(); \
         ctx.fillStyle = '#cccccc'; ctx.restore()",
    );
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#bbbbbb\"");
    eval(&mut rt, "ctx.restore()");
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#aaaaaa\"");
    // One save is still on the stack; a third restore pops it, and the
    // fourth (empty stack) is a silent no-op.
    eval(&mut rt, "ctx.restore(); ctx.restore()");
    assert_eq!(debug(&mut rt, "ctx.fillStyle"), "\"#aaaaaa\"");
}

#[test]
fn canvas_ops_are_empty_without_a_context_or_for_non_canvas_nodes() {
    let mut rt = fixture();
    assert!(rt.canvas_ops_for_test(by_id(&rt, "c")).is_empty());
    eval(&mut rt, "document.getElementById('c').getContext('webgl')");
    assert!(rt.canvas_ops_for_test(by_id(&rt, "c")).is_empty());
    assert!(rt.canvas_ops_for_test(by_id(&rt, "plain")).is_empty());
    assert!(rt.canvas_ops_for_test(rt.document().root()).is_empty());
}

#[test]
fn canvas_ops_accumulate_across_isolated_runtimes_like_the_document() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.fillRect(1, 1, 1, 1)",
    );
    let mut isolated = rt.isolated_from();
    eval(
        &mut isolated,
        "var ctx2 = document.getElementById('c').getContext('2d'); \
         ctx2.clearRect(2, 2, 2, 2)",
    );
    // Same shared host state: the recording crosses the boundary (the
    // context JS object identity itself is only observable within one
    // runtime's script; script globals are per-runtime).
    assert_eq!(
        rt.canvas_ops_for_test(by_id(&rt, "c")),
        vec![
            CanvasOp::FillRect {
                x: 1.0,
                y: 1.0,
                width: 1.0,
                height: 1.0,
                fill_style: CanvasPaintStyle::Color("#000000".to_string()),
                transform: CanvasTransform::identity(),
            },
            CanvasOp::ClearRect {
                x: 2.0,
                y: 2.0,
                width: 2.0,
                height: 2.0,
                transform: CanvasTransform::identity(),
            },
        ]
    );
}

// ---------------------------------------------------------------------------
// raster replay (canvas_rgba_for_test)
// ---------------------------------------------------------------------------

fn px(buf: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * width + x) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

#[test]
fn raster_none_without_context_or_for_non_canvas() {
    let mut rt = fixture();
    // No getContext yet -> None (distinct from an empty recording).
    assert!(rt.canvas_rgba_for_test(by_id(&rt, "c")).is_none());
    // Non-canvas element -> None even after touching getContext.
    eval(&mut rt, "document.getElementById('plain').getContext('2d')");
    assert!(rt.canvas_rgba_for_test(by_id(&rt, "plain")).is_none());
}

#[test]
fn raster_fills_rect_with_default_black() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 4; c.height = 3; \
         var ctx = c.getContext('2d'); ctx.fillRect(1, 1, 2, 1)",
    );
    let (w, h, buf) = rt.canvas_rgba_for_test(by_id(&rt, "c")).unwrap();
    assert_eq!((w, h), (4, 3));
    assert_eq!(buf.len(), 4 * 3 * 4);
    assert_eq!(px(&buf, w, 1, 1), [0, 0, 0, 255]);
    assert_eq!(px(&buf, w, 2, 1), [0, 0, 0, 255]);
    assert_eq!(px(&buf, w, 0, 1), [0, 0, 0, 0]);
    assert_eq!(px(&buf, w, 1, 0), [0, 0, 0, 0]);
    assert_eq!(px(&buf, w, 3, 1), [0, 0, 0, 0]);
}

#[test]
fn raster_respects_fill_style_and_src_over() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 2; c.height = 1; \
         var ctx = c.getContext('2d'); \
         ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 2, 1); \
         ctx.fillStyle = 'rgba(0, 0, 255, 0.5)'; ctx.fillRect(0, 0, 1, 1)",
    );
    let (w, _h, buf) = rt.canvas_rgba_for_test(by_id(&rt, "c")).unwrap();
    assert_eq!(px(&buf, w, 1, 0), [255, 0, 0, 255]);
    // Alpha 0.5 quantizes to byte 128 first (sa=128/255), so src-over
    // gives r = 255*(1-128/255) = 127 and b = 255*(128/255) = 128.
    assert_eq!(px(&buf, w, 0, 0), [127, 0, 128, 255]);
}

#[test]
fn raster_named_and_rgb_functional_colors() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 3; c.height = 1; \
         var ctx = c.getContext('2d'); \
         ctx.fillStyle = 'lime'; ctx.fillRect(0, 0, 1, 1); \
         ctx.fillStyle = 'rgb(10, 20, 30)'; ctx.fillRect(1, 0, 1, 1); \
         ctx.fillStyle = '#0f08'; ctx.fillRect(2, 0, 1, 1)",
    );
    let (w, _h, buf) = rt.canvas_rgba_for_test(by_id(&rt, "c")).unwrap();
    assert_eq!(px(&buf, w, 0, 0), [0, 255, 0, 255]);
    assert_eq!(px(&buf, w, 1, 0), [10, 20, 30, 255]);
    // #rgba expands nibbles: 0→0x00, f→0xff, 0→0x00, 8→0x88.
    assert_eq!(px(&buf, w, 2, 0), [0, 255, 0, 0x88]);
}

#[test]
fn raster_clear_rect_erases_and_negative_size_flips() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 4; c.height = 2; \
         var ctx = c.getContext('2d'); ctx.fillStyle = 'red'; \
         ctx.fillRect(3, 0, -2, 1); ctx.clearRect(2, 0, 1, 1)",
    );
    let (w, _h, buf) = rt.canvas_rgba_for_test(by_id(&rt, "c")).unwrap();
    // fillRect(3,0,-2,1) covers x in [1,3): pixels 1 and 2.
    assert_eq!(px(&buf, w, 1, 0), [255, 0, 0, 255]);
    // clearRect(2,0,1,1) erased pixel 2 back to transparent.
    assert_eq!(px(&buf, w, 2, 0), [0, 0, 0, 0]);
    assert_eq!(px(&buf, w, 0, 0), [0, 0, 0, 0]);
    assert_eq!(px(&buf, w, 3, 0), [0, 0, 0, 0]);
}

#[test]
fn raster_fractional_rect_uses_pixel_center_coverage() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 3; c.height = 1; \
         var ctx = c.getContext('2d'); ctx.fillStyle = 'blue'; \
         ctx.fillRect(0.4, 0, 1.2, 1)",
    );
    let (w, _h, buf) = rt.canvas_rgba_for_test(by_id(&rt, "c")).unwrap();
    // Rect spans x in [0.4, 1.6): pixel centers 0.5, 1.5 inside; 2.5 outside.
    assert_eq!(px(&buf, w, 0, 0), [0, 0, 255, 255]);
    assert_eq!(px(&buf, w, 1, 0), [0, 0, 255, 255]);
    assert_eq!(px(&buf, w, 2, 0), [0, 0, 0, 0]);
}

#[test]
fn raster_hsl_fill_style_paints_nothing_documented() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 1; c.height = 1; \
         var ctx = c.getContext('2d'); ctx.fillStyle = 'hsl(120, 100%, 50%)'; \
         ctx.fillRect(0, 0, 1, 1)",
    );
    let (w, _h, buf) = rt.canvas_rgba_for_test(by_id(&rt, "c")).unwrap();
    assert_eq!(px(&buf, w, 0, 0), [0, 0, 0, 0]);
}

#[test]
fn raster_oversize_backing_store_is_refused() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 32767; c.height = 32767; \
         c.getContext('2d')",
    );
    assert!(rt.canvas_rgba_for_test(by_id(&rt, "c")).is_none());
}

#[test]
fn ctx_canvas_back_reference_is_the_element() {
    let mut rt = fixture();
    assert_eq!(
        debug(
            &mut rt,
            "var c = document.getElementById('c'); c.getContext('2d').canvas === c"
        ),
        "true"
    );
}

#[test]
fn get_image_data_reads_raster_pixels() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 2; c.height = 1; \
         var ctx = c.getContext('2d'); ctx.fillStyle = '#00ff00'; \
         ctx.fillRect(1, 0, 1, 1); \
         var d = ctx.getImageData(0, 0, 2, 1); \
         console.log(d.width + 'x' + d.height + ':' + d.data.length + ':' + \
                     d.data[0] + ',' + d.data[3] + ';' + d.data[4] + ',' + d.data[7])",
    );
    assert_eq!(rt.console(), vec!["2x1:8:0,0;0,255".to_string()]);
}

#[test]
fn get_image_data_out_of_bounds_is_transparent_and_negative_flips() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 2; c.height = 1; \
         var ctx = c.getContext('2d'); ctx.fillStyle = 'blue'; \
         ctx.fillRect(0, 0, 2, 1); \
         var d = ctx.getImageData(1, 0, -2, 1); \
         console.log(d.width + ':' + d.data[2] + ',' + d.data[6]); \
         var e = ctx.getImageData(5, 5, 1, 1); \
         console.log(e.data[0] + ',' + e.data[3])",
    );
    // Negative width flips to x in [-1,1): first output pixel is the
    // out-of-canvas (-1) transparent pixel, second is canvas pixel 0.
    assert_eq!(rt.console(), vec!["2:0,255".to_string(), "0,0".to_string()]);
}

#[test]
fn get_image_data_zero_size_throws() {
    let mut rt = fixture();
    let err = rt.eval(
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.getImageData(0, 0, 0, 1)",
    );
    assert!(err.is_err(), "zero width must throw");
}

#[test]
fn to_data_url_round_trips_a_red_pixel_png() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 1; c.height = 1; \
         var ctx = c.getContext('2d'); ctx.fillStyle = '#ff0000'; \
         ctx.fillRect(0, 0, 1, 1)",
    );
    let url = eval(&mut rt, "document.getElementById('c').toDataURL()")
        .to_js_string()
        .unwrap();
    let b64 = url
        .strip_prefix("data:image/png;base64,")
        .expect("png data url prefix");
    let png = gudea_network::websocket::base64_decode(b64).expect("valid base64");
    assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    // IHDR width/height are 1x1.
    assert_eq!(&png[12..16], b"IHDR");
    assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 1);
    assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), 1);
    // The stored zlib stream ends the IDAT; a red 1x1 image's scanline is
    // filter byte 0 + (255,0,0,255) — present verbatim in stored blocks.
    assert!(
        png.windows(5).any(|w| w == [0u8, 255, 0, 0, 255]),
        "red pixel scanline must appear in the stored IDAT"
    );
}

#[test]
fn to_data_url_unknown_type_falls_back_to_png_and_non_canvas_throws() {
    let mut rt = fixture();
    let url = eval(
        &mut rt,
        "document.getElementById('c').toDataURL('image/jpeg')",
    )
    .to_js_string()
    .unwrap();
    assert!(url.starts_with("data:image/png;base64,"), "got: {url}");
    let err = rt.eval("document.getElementById('plain').toDataURL()");
    assert!(err.is_err(), "non-canvas toDataURL must throw");
}

#[test]
fn canvas_context_methods_reject_a_foreign_this() {
    let mut rt = fixture();
    // Stashing a context method and calling it on a different receiver is
    // the observable "wrong this" case: it must throw, not record.
    let result = rt.eval(
        "var ctx = document.getElementById('c').getContext('2d'); \
         var f = ctx.fillRect; f.call({}, 1, 2, 3, 4)",
    );
    assert!(result.is_err(), "expected a TypeError for a foreign this");
    assert!(rt.canvas_ops_for_test(by_id(&rt, "c")).is_empty());
}

// ---------------------------------------------------------------------------
// paths, strokes, transforms, gradients and putImageData
// ---------------------------------------------------------------------------

/// The current raster as `(width, height, rgba)`.
fn canvas_raster(rt: &Runtime) -> (u32, u32, Vec<u8>) {
    rt.canvas_rgba_for_test(by_id(rt, "c"))
        .expect("canvas raster must exist")
}

/// Every pixel with non-zero alpha, in row-major order. Used for the
/// pixel-exact stroke/path tests where listing the exact covered set is
/// clearer than asserting each transparency individually.
fn covered_pixels(buf: &[u8], width: u32, height: u32) -> Vec<(u32, u32)> {
    let mut covered = Vec::new();
    for y in 0..height {
        for x in 0..width {
            if px(buf, width, x, y)[3] != 0 {
                covered.push((x, y));
            }
        }
    }
    covered
}

#[test]
fn raster_stroke_horizontal_line_one_pixel_thick() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 6; c.height = 3; \
         var ctx = c.getContext('2d'); ctx.strokeStyle = '#ff0000'; \
         ctx.beginPath(); ctx.moveTo(0, 1); ctx.lineTo(5, 1); ctx.stroke()",
    );
    let (w, h, buf) = canvas_raster(&rt);
    assert_eq!((w, h), (6, 3));
    // DDA: length 5 -> samples at x = 0..=5 on y = 1; floor(y) picks row 1.
    for x in 0..w {
        assert_eq!(px(&buf, w, x, 1), [255, 0, 0, 255], "row 1, column {x}");
        assert_eq!(px(&buf, w, x, 0), [0, 0, 0, 0], "row 0, column {x}");
        assert_eq!(px(&buf, w, x, 2), [0, 0, 0, 0], "row 2, column {x}");
    }
}

#[test]
fn raster_stroke_vertical_line_one_pixel_thick() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 3; c.height = 6; \
         var ctx = c.getContext('2d'); ctx.strokeStyle = '#ff0000'; \
         ctx.beginPath(); ctx.moveTo(1, 0); ctx.lineTo(1, 5); ctx.stroke()",
    );
    let (w, h, buf) = canvas_raster(&rt);
    assert_eq!((w, h), (3, 6));
    for y in 0..h {
        assert_eq!(px(&buf, w, 1, y), [255, 0, 0, 255], "column 1, row {y}");
        assert_eq!(px(&buf, w, 0, y), [0, 0, 0, 0], "column 0, row {y}");
        assert_eq!(px(&buf, w, 2, y), [0, 0, 0, 0], "column 2, row {y}");
    }
}

#[test]
fn raster_stroke_diagonal_line_one_pixel_thick() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 4; c.height = 4; \
         var ctx = c.getContext('2d'); ctx.strokeStyle = '#ff0000'; \
         ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(3, 3); ctx.stroke()",
    );
    let (w, h, buf) = canvas_raster(&rt);
    // length = 3*sqrt(2) ~= 4.243 -> 5 DDA steps at (0,0) .. (3,3); the
    // intermediate samples floor onto the same pixels, so the painted set is
    // exactly the diagonal.
    assert_eq!(
        covered_pixels(&buf, w, h),
        vec![(0, 0), (1, 1), (2, 2), (3, 3)]
    );
}

#[test]
fn raster_stroke_thickness_three_spans_three_rows() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 4; c.height = 5; \
         var ctx = c.getContext('2d'); ctx.strokeStyle = '#ff0000'; \
         ctx.lineWidth = 3; \
         ctx.beginPath(); ctx.moveTo(0, 2); ctx.lineTo(3, 2); ctx.stroke()",
    );
    let (w, h, buf) = canvas_raster(&rt);
    // Perpendicular offsets -1, 0, +1 from y = 2: rows 1, 2 and 3.
    assert_eq!(
        covered_pixels(&buf, w, h),
        vec![
            (0, 1),
            (1, 1),
            (2, 1),
            (3, 1),
            (0, 2),
            (1, 2),
            (2, 2),
            (3, 2),
            (0, 3),
            (1, 3),
            (2, 3),
            (3, 3),
        ]
    );
}

#[test]
fn raster_stroke_thickness_three_diagonal_pixels() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 5; c.height = 5; \
         var ctx = c.getContext('2d'); ctx.strokeStyle = '#ff0000'; \
         ctx.lineWidth = 3; \
         ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(4, 4); ctx.stroke()",
    );
    let (w, h, buf) = canvas_raster(&rt);
    // Algorithm-derived set (see `rasterize_stroke`): ceil(5.656...) = 6 DDA
    // steps at t = i/6, each contributing the three perpendicular offsets
    // -1, 0, +1 floored into pixels. The band is three pixels wide but the
    // perpendicular integer offsets leave the documented small gaps.
    assert_eq!(
        covered_pixels(&buf, w, h),
        vec![
            (0, 0),
            (2, 0),
            (1, 1),
            (2, 1),
            (3, 1),
            (0, 2),
            (1, 2),
            (2, 2),
            (4, 2),
            (1, 3),
            (3, 3),
            (4, 3),
            (2, 4),
            (3, 4),
            (4, 4),
        ]
    );
}

#[test]
fn raster_fill_rect_path_polygon() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 6; c.height = 6; \
         var ctx = c.getContext('2d'); ctx.fillStyle = '#00ff00'; \
         ctx.beginPath(); ctx.rect(1, 1, 4, 4); ctx.fill()",
    );
    let (w, h, buf) = canvas_raster(&rt);
    let mut expected = Vec::new();
    for y in 1..5 {
        for x in 1..5 {
            expected.push((x, y));
        }
    }
    assert_eq!(covered_pixels(&buf, w, h), expected);
    assert_eq!(px(&buf, w, 1, 1), [0, 255, 0, 255]);
}

#[test]
fn raster_fill_triangle_uses_even_odd_scanline() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 6; c.height = 6; \
         var ctx = c.getContext('2d'); ctx.fillStyle = '#0000ff'; \
         ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(6, 0); ctx.lineTo(0, 6); \
         ctx.closePath(); ctx.fill()",
    );
    let (w, h, buf) = canvas_raster(&rt);
    // Scanline coverage of the half-open triangle x + y < 6 for pixel
    // centers: row r covers columns 0 ..= 4 - r.
    let mut expected = Vec::new();
    for y in 0..5 {
        for x in 0..=(4 - y) {
            expected.push((x, y));
        }
    }
    assert_eq!(covered_pixels(&buf, w, h), expected);
}

#[test]
fn raster_fill_path_honours_translate_and_scale() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 8; c.height = 8; \
         var ctx = c.getContext('2d'); ctx.fillStyle = '#0000ff'; \
         ctx.beginPath(); ctx.rect(0, 0, 2, 2); \
         ctx.translate(4, 4); ctx.scale(2, 2); ctx.fill()",
    );
    let (w, h, buf) = canvas_raster(&rt);
    // The path is user space and is painted with the CTM in effect at fill
    // time: (0,0)..(2,2) maps to device (4,4)..(8,8).
    let mut expected = Vec::new();
    for y in 4..8 {
        for x in 4..8 {
            expected.push((x, y));
        }
    }
    assert_eq!(covered_pixels(&buf, w, h), expected);
}

#[test]
fn raster_fillrect_honours_translate() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 6; c.height = 6; \
         var ctx = c.getContext('2d'); ctx.fillStyle = '#ff0000'; \
         ctx.translate(2, 0); ctx.fillRect(0, 0, 2, 2)",
    );
    let (w, h, buf) = canvas_raster(&rt);
    assert_eq!(
        covered_pixels(&buf, w, h),
        vec![(2, 0), (3, 0), (2, 1), (3, 1)]
    );
    assert_eq!(px(&buf, w, 2, 0), [255, 0, 0, 255]);
}

#[test]
fn raster_settransform_and_resettransform() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 6; c.height = 2; \
         var ctx = c.getContext('2d'); ctx.fillStyle = '#ff0000'; \
         ctx.setTransform(2, 0, 0, 2, 0, 0); ctx.fillRect(1, 0, 1, 1); \
         ctx.resetTransform(); ctx.fillRect(0, 0, 1, 1)",
    );
    let (w, h, buf) = canvas_raster(&rt);
    // setTransform(2,0,0,2,0,0) maps the unit rect at (1,0) to device
    // x in [2,4), y in [0,2); the reset rect covers pixel (0,0).
    assert_eq!(
        covered_pixels(&buf, w, h),
        vec![(0, 0), (2, 0), (3, 0), (2, 1), (3, 1)]
    );
}

#[test]
fn raster_linear_gradient_interpolates_three_pixels() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 3; c.height = 1; \
         var ctx = c.getContext('2d'); \
         var g = ctx.createLinearGradient(0, 0, 2, 0); \
         g.addColorStop(0, '#000000'); g.addColorStop(1, '#ffffff'); \
         ctx.fillStyle = g; ctx.fillRect(0, 0, 3, 1)",
    );
    let (w, _h, buf) = canvas_raster(&rt);
    // Pixel centers at x = 0.5, 1.5, 2.5 project to t = 0.25, 0.75 and 1.25;
    // t >= the last stop extends the last stop's color (255 everywhere).
    assert_eq!(px(&buf, w, 0, 0), [64, 64, 64, 255]);
    assert_eq!(px(&buf, w, 1, 0), [191, 191, 191, 255]);
    assert_eq!(px(&buf, w, 2, 0), [255, 255, 255, 255]);
}

#[test]
fn canvas_gradient_paint_style_has_stable_serialized_form() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 3; c.height = 1; \
         var ctx = c.getContext('2d'); \
         var g = ctx.createLinearGradient(0, 0, 2, 0); \
         g.addColorStop(0, '#000000'); g.addColorStop(1, '#ffffff'); \
         ctx.fillStyle = g; ctx.fillRect(0, 0, 3, 1)",
    );
    let ops = rt.canvas_ops_for_test(by_id(&rt, "c"));
    let CanvasOp::FillRect { fill_style, .. } = &ops[0] else {
        panic!("expected a recorded fillRect, got {:?}", ops[0]);
    };
    // The documented stable string form (see `CanvasLinearGradient`'s Display
    // impl): endpoints, then insertion-ordered `offset:color` stops.
    assert_eq!(
        fill_style.to_string(),
        "linear-gradient|0|0|2|0|0:#000000|1:#ffffff"
    );
}

#[test]
fn canvas_fillstyle_gradient_assignment_is_the_identity() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         var g = ctx.createLinearGradient(0, 0, 10, 0); \
         console.log(ctx.fillStyle === g); \
         ctx.fillStyle = g; \
         console.log(ctx.fillStyle === g); \
         console.log(typeof ctx.fillStyle)",
    );
    // Before assignment fillStyle is still the initial color string; after it
    // is the identical CanvasGradient object (the spec's union).
    assert_eq!(
        rt.console(),
        vec![
            "false".to_string(),
            "true".to_string(),
            "object".to_string()
        ]
    );
}

#[test]
fn canvas_save_restore_keeps_stroke_style_line_width_and_transform() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 8; c.height = 8; \
         var ctx = c.getContext('2d'); \
         ctx.strokeStyle = '#ff0000'; ctx.lineWidth = 3; ctx.translate(5, 5); \
         ctx.save(); \
         ctx.strokeStyle = '#00ff00'; ctx.lineWidth = 1; ctx.translate(1, 1); \
         ctx.restore(); \
         console.log(ctx.strokeStyle + ':' + ctx.lineWidth); \
         ctx.fillRect(0, 0, 1, 1)",
    );
    assert_eq!(rt.console(), vec!["#ff0000:3".to_string()]);
    let (w, _h, buf) = canvas_raster(&rt);
    // The restored transform is translate(5,5) again, so the default-black
    // 1x1 fillRect lands on pixel (5,5) and not on (6,6).
    assert_eq!(px(&buf, w, 5, 5), [0, 0, 0, 255]);
    assert_eq!(px(&buf, w, 6, 6), [0, 0, 0, 0]);
}

#[test]
fn raster_put_image_data_writes_verbatim_without_compositing() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 4; c.height = 2; \
         var ctx = c.getContext('2d'); ctx.fillStyle = '#ff0000'; \
         ctx.fillRect(0, 0, 4, 2); \
         ctx.putImageData({ width: 2, height: 1, data: [1, 2, 3, 4, 5, 6, 7, 8] }, 1, 1); \
         ctx.putImageData({ width: 1, height: 1, data: [9, 10, 11, 0] }, 0, 0)",
    );
    let (w, _h, buf) = canvas_raster(&rt);
    // Source bytes land verbatim: (1,1) and (2,1) are replaced, including
    // alpha (no src-over against the red underneath).
    assert_eq!(px(&buf, w, 1, 1), [1, 2, 3, 4]);
    assert_eq!(px(&buf, w, 2, 1), [5, 6, 7, 8]);
    // The fully transparent write replaces red with (9,10,11,0) outright.
    assert_eq!(px(&buf, w, 0, 0), [9, 10, 11, 0]);
    // Untouched pixels keep the red fill.
    assert_eq!(px(&buf, w, 0, 1), [255, 0, 0, 255]);
    assert_eq!(px(&buf, w, 3, 1), [255, 0, 0, 255]);
    assert_eq!(px(&buf, w, 1, 0), [255, 0, 0, 255]);
}

#[test]
fn canvas_invalid_line_width_assignments_are_ignored() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.lineWidth = 2; \
         ctx.lineWidth = 0; ctx.lineWidth = -1; ctx.lineWidth = NaN; \
         ctx.lineWidth = Infinity; ctx.lineWidth = -Infinity; \
         console.log(ctx.lineWidth); \
         ctx.lineWidth = '3.5'; console.log(ctx.lineWidth)",
    );
    // The spec ignores zero/negative/non-finite assignments; a numeric string
    // converts per WebIDL `double`.
    assert_eq!(rt.console(), vec!["2".to_string(), "3.5".to_string()]);
    assert_eq!(debug(&mut rt, "ctx.lineWidth"), "3.5");
}

#[test]
fn canvas_stroke_style_and_line_width_initial_values() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d')",
    );
    assert_eq!(debug(&mut rt, "ctx.strokeStyle"), "\"#000000\"");
    assert_eq!(debug(&mut rt, "ctx.lineWidth"), "1");
    // Invalid strokeStyle assignments are ignored exactly like fillStyle.
    eval(
        &mut rt,
        "ctx.strokeStyle = '#0000ff'; ctx.strokeStyle = 'not-a-color'; \
         ctx.strokeStyle = ''",
    );
    assert_eq!(debug(&mut rt, "ctx.strokeStyle"), "\"#0000ff\"");
}

#[test]
fn canvas_create_radial_gradient_returns_null_documented() {
    let mut rt = fixture();
    // Documented non-goal: radial gradients are not implemented, and the
    // factory returns null instead of a gradient that would paint wrongly.
    assert_eq!(
        debug(
            &mut rt,
            "document.getElementById('c').getContext('2d') \
             .createRadialGradient(0, 0, 1, 2, 2, 3)"
        ),
        "null"
    );
}

#[test]
fn canvas_to_blob_is_absent_and_throws() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d')",
    );
    // Deliberately not faked (it would need async tasks): the member does not
    // exist, so calling it throws rather than lying synchronously.
    assert_eq!(debug(&mut rt, "typeof ctx.toBlob"), "\"undefined\"");
    assert!(rt.eval("ctx.toBlob(function (b) {})").is_err());
}

#[test]
fn canvas_create_linear_gradient_requires_finite_arguments() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d')",
    );
    // IDL `double` arguments reject NaN/Infinity...
    assert!(
        rt.eval("ctx.createLinearGradient(0, 0, Infinity, 0)")
            .is_err(),
        "infinite coordinate must throw"
    );
    assert!(
        rt.eval("ctx.createLinearGradient(0, 0, NaN, 0)").is_err(),
        "NaN coordinate must throw"
    );
    // ...and missing required arguments throw too.
    assert!(
        rt.eval("ctx.createLinearGradient(0, 0)").is_err(),
        "missing coordinates must throw"
    );
    assert_eq!(
        debug(
            &mut rt,
            "typeof ctx.createLinearGradient(0, 0, 10, 0).addColorStop"
        ),
        "\"function\""
    );
}

#[test]
fn canvas_gradient_add_color_stop_validates_offset_and_color() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         var g = ctx.createLinearGradient(0, 0, 2, 0)",
    );
    assert!(
        rt.eval("g.addColorStop(1.5, '#ff0000')").is_err(),
        "offset above 1 must throw"
    );
    assert!(
        rt.eval("g.addColorStop(-0.1, '#ff0000')").is_err(),
        "negative offset must throw"
    );
    assert!(
        rt.eval("g.addColorStop(0, 'not-a-color')").is_err(),
        "invalid color must throw"
    );
    assert!(
        rt.eval("g.addColorStop(0)").is_err(),
        "missing color must throw"
    );
    // A valid pair of stops paints; alpha interpolates in straight sRGB too.
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 2; c.height = 1; \
         g.addColorStop(0, '#ff0000'); g.addColorStop(1, 'rgba(0, 0, 255, 0.5)'); \
         ctx.fillStyle = g; ctx.fillRect(0, 0, 2, 1)",
    );
    let (w, _h, buf) = canvas_raster(&rt);
    // Pixel centers at x = 0.5 and 1.5 -> t = 0.25 and 0.75. At t = 0.25:
    // r = 191, b = 64, a = 223 (0.5 alpha quantizes to 128 first).
    assert_eq!(px(&buf, w, 0, 0), [191, 0, 64, 223]);
    // At t = 0.75: r = 64, b = 191, a = 160.
    assert_eq!(px(&buf, w, 1, 0), [64, 0, 191, 160]);
}

#[test]
fn canvas_stroke_and_fill_record_path_ops() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.strokeStyle = '#ff0000'; ctx.lineWidth = 2; \
         ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(2, 0); ctx.stroke()",
    );
    assert_eq!(
        rt.canvas_ops_for_test(by_id(&rt, "c")),
        vec![CanvasOp::Stroke {
            subpaths: vec![CanvasSubpath {
                points: vec![(0.0, 0.0), (2.0, 0.0)],
                closed: false,
            }],
            stroke_style: CanvasPaintStyle::Color("#ff0000".to_string()),
            line_width: 2.0,
            transform: CanvasTransform::identity(),
        }]
    );
}

#[test]
fn canvas_fill_op_records_the_transform_in_effect_at_paint_time() {
    let mut rt = fixture();
    // The path is built before `translate`, but fill paints it with the CTM
    // current at paint time (paths live in user space).
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d'); \
         ctx.beginPath(); ctx.rect(1, 2, 3, 4); \
         ctx.translate(5, 6); ctx.fill()",
    );
    assert_eq!(
        rt.canvas_ops_for_test(by_id(&rt, "c")),
        vec![CanvasOp::Fill {
            subpaths: vec![CanvasSubpath {
                points: vec![(1.0, 2.0), (4.0, 2.0), (4.0, 6.0), (1.0, 6.0)],
                closed: true,
            }],
            fill_style: CanvasPaintStyle::Color("#000000".to_string()),
            transform: CanvasTransform {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                e: 5.0,
                f: 6.0,
            },
        }]
    );
}

#[test]
fn canvas_put_image_data_records_bytes() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "document.getElementById('c').getContext('2d').putImageData(\
         { width: 1, height: 1, data: [9, 10, 11, 12] }, 3, 4)",
    );
    assert_eq!(
        rt.canvas_ops_for_test(by_id(&rt, "c")),
        vec![CanvasOp::PutImageData {
            dx: 3,
            dy: 4,
            width: 1,
            height: 1,
            data: vec![9, 10, 11, 12],
        }]
    );
}

#[test]
fn canvas_put_image_data_rejects_non_image_like_values() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var ctx = document.getElementById('c').getContext('2d')",
    );
    assert!(rt.eval("ctx.putImageData(42, 0, 0)").is_err());
    assert!(
        rt.eval("ctx.putImageData({ width: 1, height: 1 }, 0, 0)")
            .is_err(),
        "missing data must throw"
    );
    // A zero-area image writes nothing and records nothing (documented).
    assert!(rt
        .eval("ctx.putImageData({ width: 0, height: 0, data: [] }, 0, 0)")
        .is_ok());
    assert!(rt.canvas_ops_for_test(by_id(&rt, "c")).is_empty());
}

#[test]
fn raster_stroke_closepath_draws_the_closing_edge() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 4; c.height = 4; \
         var ctx = c.getContext('2d'); ctx.strokeStyle = '#ff0000'; \
         ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(3, 0); ctx.lineTo(3, 3); \
         ctx.closePath(); ctx.stroke()",
    );
    let (w, h, buf) = canvas_raster(&rt);
    // Two axis-aligned edges plus the diagonal closing edge back to (0,0).
    assert_eq!(
        covered_pixels(&buf, w, h),
        vec![
            (0, 0),
            (1, 0),
            (2, 0),
            (3, 0),
            (1, 1),
            (3, 1),
            (2, 2),
            (3, 2),
            (3, 3),
        ]
    );
    // `beginPath` starts a fresh path: the next stroke records only its own
    // subpath, and the first stroke's pixels stay painted.
    eval(
        &mut rt,
        "ctx.beginPath(); ctx.moveTo(0, 3); ctx.lineTo(1, 3); ctx.stroke()",
    );
    assert_eq!(rt.canvas_ops_for_test(by_id(&rt, "c")).len(), 2);
    let (w, h, buf) = canvas_raster(&rt);
    assert_eq!(px(&buf, w, 0, 3), [255, 0, 0, 255]);
    assert_eq!(px(&buf, w, 1, 3), [255, 0, 0, 255]);
    assert_eq!(
        covered_pixels(&buf, w, h),
        vec![
            (0, 0),
            (1, 0),
            (2, 0),
            (3, 0),
            (1, 1),
            (3, 1),
            (2, 2),
            (3, 2),
            (0, 3),
            (1, 3),
            (3, 3),
        ]
    );
}

#[test]
fn raster_fill_two_subpaths_hollow_out_with_even_odd() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 4; c.height = 4; \
         var ctx = c.getContext('2d'); ctx.fillStyle = '#00ff00'; \
         ctx.beginPath(); ctx.rect(0, 0, 4, 4); ctx.rect(1, 1, 2, 2); \
         ctx.fill()",
    );
    let (w, h, buf) = canvas_raster(&rt);
    // Even-odd across the whole path: the inner subpath becomes a hole, so
    // rows 1 and 2 keep only their outer columns.
    assert_eq!(
        covered_pixels(&buf, w, h),
        vec![
            (0, 0),
            (1, 0),
            (2, 0),
            (3, 0),
            (0, 1),
            (3, 1),
            (0, 2),
            (3, 2),
            (0, 3),
            (1, 3),
            (2, 3),
            (3, 3),
        ]
    );
}

#[test]
fn line_to_after_close_path_continues_from_the_subpath_start() {
    let mut rt = fixture();
    // Per spec, `closePath` leaves the current point at the subpath's start,
    // so the trailing `lineTo(0, 3)` draws a new subpath from (0,0) down.
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 4; c.height = 4; \
         var ctx = c.getContext('2d'); ctx.strokeStyle = '#ff0000'; \
         ctx.beginPath(); ctx.moveTo(0, 0); ctx.lineTo(3, 0); ctx.closePath(); \
         ctx.lineTo(0, 3); ctx.stroke()",
    );
    let (w, h, buf) = canvas_raster(&rt);
    assert_eq!(
        covered_pixels(&buf, w, h),
        vec![(0, 0), (1, 0), (2, 0), (3, 0), (0, 1), (0, 2), (0, 3),]
    );
    // The recorded op holds two subpaths: the closed one and the open
    // continuation.
    let ops = rt.canvas_ops_for_test(by_id(&rt, "c"));
    let CanvasOp::Stroke { subpaths, .. } = &ops[0] else {
        panic!("expected a recorded stroke, got {:?}", ops[0]);
    };
    assert_eq!(
        subpaths,
        &vec![
            CanvasSubpath {
                points: vec![(0.0, 0.0), (3.0, 0.0)],
                closed: true,
            },
            CanvasSubpath {
                points: vec![(0.0, 0.0), (0.0, 3.0)],
                closed: false,
            },
        ]
    );
}

#[test]
fn put_image_data_round_trips_get_image_data() {
    let mut rt = fixture();
    eval(
        &mut rt,
        "var c = document.getElementById('c'); c.width = 3; c.height = 2; \
         var ctx = c.getContext('2d'); ctx.fillStyle = '#00ff00'; \
         ctx.fillRect(0, 0, 1, 1); \
         var snapshot = ctx.getImageData(0, 0, 3, 2); \
         ctx.clearRect(0, 0, 3, 2); \
         ctx.putImageData(snapshot, 0, 0)",
    );
    let (w, _h, buf) = canvas_raster(&rt);
    // The plain-object stand-in round-trips: the green pixel survives
    // getImageData -> clearRect -> putImageData, and untouched pixels are
    // still transparent.
    assert_eq!(px(&buf, w, 0, 0), [0, 255, 0, 255]);
    assert_eq!(px(&buf, w, 1, 0), [0, 0, 0, 0]);
    assert_eq!(px(&buf, w, 2, 1), [0, 0, 0, 0]);
}
