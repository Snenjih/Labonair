use crate::{
    App, Asset, AssetLogger, Bounds, DevicePixels, Element, ElementId, Hitbox, ImageCacheError,
    InteractiveElement, Interactivity, IntoElement, LayoutId, ObjectFit, RenderImage, SharedString,
    Size, StyleRefinement, Styled, SvgRenderer, SvgSize, Window, SMOOTH_SVG_SCALE_FACTOR,
    swap_rgba_pa_to_bgra,
};
use anyhow::anyhow;
use image::{Frame, ImageBuffer, Rgba};
use smallvec::SmallVec;
use std::{future::Future, sync::Arc};
use util::ResultExt;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct ArtworkRequest {
    path: SharedString,
    target_size: Size<DevicePixels>,
}

#[derive(Clone)]
enum ArtworkLoader {}

impl Asset for ArtworkLoader {
    type Source = ArtworkRequest;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(
        source: Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let asset_source = cx.asset_source().clone();
        let renderer = cx.svg_renderer();
        async move {
            let bytes = asset_source
                .load(source.path.as_ref())?
                .ok_or_else(|| ImageCacheError::Asset(source.path.clone()))?;
            rasterize(&bytes, source.target_size, &renderer)
        }
    }
}

fn rasterize(
    bytes: &[u8],
    target_size: Size<DevicePixels>,
    renderer: &SvgRenderer,
) -> Result<Arc<RenderImage>, ImageCacheError> {
    let raster_size = target_size.map(|size| {
        DevicePixels(((size.0 as f32 * SMOOTH_SVG_SCALE_FACTOR).ceil() as i32).max(1))
    });
    let pixmap = renderer.render_pixmap(bytes, SvgSize::Size(raster_size))?;
    let mut buffer = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(
        pixmap.width(),
        pixmap.height(),
        pixmap.take(),
    )
    .ok_or_else(|| anyhow!("SVG raster dimensions did not match its pixel buffer"))?;

    for pixel in buffer.chunks_exact_mut(4) {
        swap_rgba_pa_to_bgra(pixel);
    }

    Ok(Arc::new(RenderImage::new(SmallVec::from_elem(
        Frame::new(buffer),
        1,
    ))))
}

/// A full-color SVG rendered at the element's output pixel size.
pub struct SvgArtwork {
    interactivity: Interactivity,
    path: Option<SharedString>,
}

/// Create an element that preserves an SVG's original colors.
#[track_caller]
pub fn svg_artwork() -> SvgArtwork {
    SvgArtwork {
        interactivity: Interactivity::new(),
        path: None,
    }
}

impl SvgArtwork {
    /// Set the path to the SVG asset for this element.
    pub fn path(mut self, path: impl Into<SharedString>) -> Self {
        self.path = Some(path.into());
        self
    }
}

impl Element for SvgArtwork {
    type RequestLayoutState = ();
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        self.interactivity.element_id.clone()
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.interactivity.source_location()
    }

    fn request_layout(
        &mut self,
        global_id: Option<&crate::GlobalElementId>,
        inspector_id: Option<&crate::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (
            self.interactivity.request_layout(
                global_id,
                inspector_id,
                window,
                cx,
                |style, window, cx| window.request_layout(style, None, cx),
            ),
            (),
        )
    }

    fn prepaint(
        &mut self,
        global_id: Option<&crate::GlobalElementId>,
        inspector_id: Option<&crate::InspectorElementId>,
        bounds: Bounds<crate::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.interactivity.prepaint(
            global_id,
            inspector_id,
            bounds,
            bounds.size,
            window,
            cx,
            |_, _, hitbox, _, _| hitbox,
        )
    }

    fn paint(
        &mut self,
        global_id: Option<&crate::GlobalElementId>,
        inspector_id: Option<&crate::InspectorElementId>,
        bounds: Bounds<crate::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(path) = self.path.clone() else {
            return;
        };

        let scale_factor = window.scale_factor();
        let target_size = bounds
            .size
            .map(|pixels| DevicePixels((pixels.0 * scale_factor).ceil() as i32));
        if target_size.width.0 <= 0 || target_size.height.0 <= 0 {
            return;
        }
        let request = ArtworkRequest { path, target_size };

        self.interactivity.paint(
            global_id,
            inspector_id,
            bounds,
            hitbox.as_ref(),
            window,
            cx,
            |style, window, cx| {
                if let Some(Ok(image)) =
                    window.use_asset::<AssetLogger<ArtworkLoader>>(&request, cx)
                {
                    let image_bounds = ObjectFit::Contain.get_bounds(bounds, image.size(0));
                    let corner_radii = style
                        .corner_radii
                        .to_pixels(window.rem_size())
                        .clamp_radii_for_quad_size(image_bounds.size);
                    window
                        .paint_image(image_bounds, corner_radii, image, 0, false)
                        .log_err();
                }
            },
        );
    }
}

impl Styled for SvgArtwork {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.interactivity.base_style
    }
}

impl InteractiveElement for SvgArtwork {
    fn interactivity(&mut self) -> &mut Interactivity {
        &mut self.interactivity
    }
}

impl IntoElement for SvgArtwork {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rasterizes_full_color_artwork_at_the_target_device_size() {
        let renderer = SvgRenderer::new(Arc::new(()));
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><path fill="#ff0000" d="M0 0h2v2H0z"/></svg>"##;

        for (target, expected) in [(8, 16), (12, 24)] {
            let image = rasterize(
                svg,
                Size {
                    width: DevicePixels(target),
                    height: DevicePixels(target),
                },
                &renderer,
            )
            .expect("SVG should rasterize");

            assert_eq!(image.size(0).width, DevicePixels(expected));
            assert_eq!(image.size(0).height, DevicePixels(expected));
            let bytes = image.as_bytes(0).expect("render image has pixel data");
            assert_eq!(&bytes[4 * (8 * expected as usize + 8)..][..4], &[0, 0, 255, 255]);
        }
    }
}
