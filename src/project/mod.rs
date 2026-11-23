mod reader;
mod v1;
mod validate;
mod writer;

use crate::core::{
    camera::OrbitCamera, document::ActiveLayerPart, surface::LayerId, uv_view::UvViewTransform,
    viewport_shading::ViewportShading, viewport_visibility::ViewportSceneVisibility,
    wireframe::WireframeStyle,
};

use std::sync::LazyLock;

use glam::{Quat, Vec2, Vec3};

const DEFAULT_VIEW_RESOURCE: &str = "project/default.view.ron";

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectEditorState {
    pub document_focus: DocumentFocusState,
    pub view: EditorViewState,
    pub layer_tree: LayerTreeEditorState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocumentFocusState {
    pub active_layer_id: LayerId,
    pub active_layer_part: ActiveLayerPart,
    pub focused_material_index: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EditorViewState {
    pub camera: OrbitCamera,
    pub shading: ViewportShading,
    pub gizmo_visible: bool,
    pub background_color: [f32; 3],
    pub viewport_wireframe_visible: bool,
    pub viewport_wireframe: WireframeStyle,
    pub scene_visibility: ViewportSceneVisibility,
    pub surface_mirror_x_enabled: bool,
    pub surface_mirror_x_plane: f32,
    pub surface_mirror_x_plane_visible: bool,
    pub uv_view_transform: UvViewTransform,
    pub uv_background_color: [f32; 3],
    pub uv_wireframe_visible: bool,
    pub uv_wireframe: WireframeStyle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerTreeEditorState {
    pub collapsed_layer_group_ids: Vec<LayerId>,
}

static DEFAULT_VIEW: LazyLock<Result<EditorViewState, String>> = LazyLock::new(|| {
    let view: EditorViewStateV1 = crate::persistence::parse_ron(
        crate::embedded_resources::text(DEFAULT_VIEW_RESOURCE)?,
        "embedded default project view",
    )?;
    validate::validate_editor_view_state_v1(&view).map_err(|error| error.to_string())?;
    Ok(decode_editor_view_state(&view))
});

pub(crate) fn default_editor_view_state() -> EditorViewState {
    DEFAULT_VIEW
        .as_ref()
        .expect("embedded default project view must be valid")
        .clone()
}

pub(crate) fn decode_editor_view_state(view: &EditorViewStateV1) -> EditorViewState {
    let camera = view.viewport_3d.camera.with_valid_clip_planes();
    EditorViewState {
        camera: OrbitCamera {
            target: Vec3::from_array(camera.target),
            orientation: Quat::from_array(camera.orientation),
            distance: camera.distance,
            projection: match camera.projection {
                CameraProjectionV1::Perspective => {
                    crate::core::camera::CameraProjection::Perspective
                }
                CameraProjectionV1::Orthographic => {
                    crate::core::camera::CameraProjection::Orthographic
                }
            },
            fov_y_radians: camera.fov_y_radians,
            orthographic_height: camera.orthographic_height,
            near: camera.near,
            far: camera.far,
        },
        shading: match view.viewport_3d.shading {
            ViewportShadingV1::Unlit => ViewportShading::Unlit,
            ViewportShadingV1::Shade => ViewportShading::Shade,
        },
        gizmo_visible: view.viewport_3d.gizmo_visible,
        background_color: view.viewport_3d.background_color,
        viewport_wireframe_visible: view.viewport_3d.wireframe.visible,
        viewport_wireframe: WireframeStyle::new(
            view.viewport_3d.wireframe.color,
            view.viewport_3d.wireframe.opacity,
        ),
        scene_visibility: ViewportSceneVisibility::default(),
        surface_mirror_x_enabled: view.viewport_3d.surface_mirror.x_enabled,
        surface_mirror_x_plane: view.viewport_3d.surface_mirror.x_plane,
        surface_mirror_x_plane_visible: view.viewport_3d.surface_mirror.x_plane_visible,
        uv_view_transform: UvViewTransform {
            center_uv: Vec2::from_array(view.uv.transform.center_uv),
            zoom: view.uv.transform.zoom,
            rotation_radians: view.uv.transform.rotation_radians,
        },
        uv_background_color: view.uv.background_color,
        uv_wireframe_visible: view.uv.wireframe.visible,
        uv_wireframe: WireframeStyle::new(view.uv.wireframe.color, view.uv.wireframe.opacity),
    }
}

impl ProjectEditorState {
    #[cfg(test)]
    pub(crate) fn for_document(
        _document: &crate::core::document::Document,
        active_layer_id: LayerId,
    ) -> Self {
        Self {
            document_focus: DocumentFocusState {
                active_layer_id,
                active_layer_part: ActiveLayerPart::Content,
                focused_material_index: 0,
            },
            view: default_editor_view_state(),
            layer_tree: LayerTreeEditorState {
                collapsed_layer_group_ids: Vec::new(),
            },
        }
    }
}

pub use reader::{LoadedProject, LoadedSurface, OpenProjectError, open_project};
pub use v1::*;
pub use validate::{ProjectValidationError, validate_project_v1};
pub use writer::{SaveProjectError, save_project};

#[cfg(test)]
mod tests {
    use super::*;

    const CAMERA_PREFIX: &str = "(target:(0.0,0.0,0.0),orientation:(0.0,0.0,0.0,1.0),distance:3.0,projection:Perspective,fov_y_radians:0.8,orthographic_height:2.0,";

    #[test]
    fn camera_v1_clip_fields_are_optional_and_always_serialized() {
        for (fields, expected) in [
            ("", (0.1, 200.0)),
            ("near:0.025,", (0.025, 200.0)),
            ("far:500.0,", (0.1, 500.0)),
            ("near:0.025,far:500.0,", (0.025, 500.0)),
        ] {
            let camera: Camera3dStateV1 =
                ron::from_str(&format!("{CAMERA_PREFIX}{fields})")).unwrap();
            assert_eq!((camera.near, camera.far), expected);
            let encoded = ron::ser::to_string(&camera).unwrap();
            assert!(encoded.contains("near:"));
            assert!(encoded.contains("far:"));
            assert_eq!(ron::from_str::<Camera3dStateV1>(&encoded).unwrap(), camera);
        }
    }

    #[test]
    fn camera_v1_repairs_invalid_clip_planes_without_ui_range_clamping() {
        let baseline: EditorViewStateV1 =
            ron::from_str(crate::embedded_resources::text(DEFAULT_VIEW_RESOURCE).unwrap()).unwrap();
        for (near, far, expected) in [
            (f32::NAN, 500.0, (0.1, 500.0)),
            (f32::INFINITY, 500.0, (0.1, 500.0)),
            (f32::NEG_INFINITY, 500.0, (0.1, 500.0)),
            (0.0, 500.0, (0.1, 500.0)),
            (-1.0, 500.0, (0.1, 500.0)),
            (0.025, f32::NAN, (0.025, 200.0)),
            (0.025, f32::INFINITY, (0.025, 200.0)),
            (0.025, f32::NEG_INFINITY, (0.025, 200.0)),
            (0.025, 0.0, (0.025, 200.0)),
            (0.025, -1.0, (0.025, 200.0)),
            (f32::NAN, f32::NAN, (0.1, 200.0)),
            (1.0, 1.0, (0.1, 200.0)),
            (2.0, 1.0, (0.1, 200.0)),
            (500.0, -1.0, (0.1, 200.0)),
            (-1.0, 0.05, (0.1, 200.0)),
            (0.00001, 100_000.0, (0.00001, 100_000.0)),
            (20.0, 100_000.0, (20.0, 100_000.0)),
        ] {
            let mut view = baseline.clone();
            view.viewport_3d.camera.near = near;
            view.viewport_3d.camera.far = far;
            // Exercise the same RON path as project loading, including NaN/inf.
            let encoded = ron::ser::to_string(&view).unwrap();
            let view: EditorViewStateV1 = ron::from_str(&encoded).unwrap();
            validate::validate_editor_view_state_v1(&view).unwrap();
            let camera = decode_editor_view_state(&view).camera;
            assert_eq!((camera.near, camera.far), expected);
        }
    }

    #[test]
    fn camera_v1_clip_fields_reject_type_mismatch_and_invalid_syntax() {
        for fields in ["near:\"invalid\",", "far:\"invalid\",", "near:,"] {
            assert!(
                ron::from_str::<Camera3dStateV1>(&format!("{CAMERA_PREFIX}{fields})")).is_err()
            );
        }
    }

    #[test]
    fn embedded_default_view_is_valid_and_roundtrips() {
        let view: EditorViewStateV1 =
            ron::from_str(crate::embedded_resources::text(DEFAULT_VIEW_RESOURCE).unwrap())
                .expect("default view parses");
        validate::validate_editor_view_state_v1(&view).expect("default view validates");
        let encoded = ron::ser::to_string(&view).expect("default view serializes");
        let decoded: EditorViewStateV1 = ron::from_str(&encoded).expect("default view roundtrips");
        assert_eq!(decoded, view);
        assert_eq!(default_editor_view_state(), decode_editor_view_state(&view));
    }

    #[test]
    fn view_validation_rejects_invalid_color_opacity_mirror_and_transform() {
        let baseline: EditorViewStateV1 =
            ron::from_str(crate::embedded_resources::text(DEFAULT_VIEW_RESOURCE).unwrap()).unwrap();

        let mut view = baseline.clone();
        view.viewport_3d.background_color[0] = f32::NAN;
        assert!(validate::validate_editor_view_state_v1(&view).is_err());

        let mut view = baseline.clone();
        view.uv.wireframe.opacity = 1.01;
        assert!(validate::validate_editor_view_state_v1(&view).is_err());

        let mut view = baseline.clone();
        view.viewport_3d.surface_mirror.x_plane = f32::INFINITY;
        assert!(validate::validate_editor_view_state_v1(&view).is_err());

        let mut view = baseline;
        view.uv.transform.zoom = 0.0;
        assert!(validate::validate_editor_view_state_v1(&view).is_err());
    }
}
