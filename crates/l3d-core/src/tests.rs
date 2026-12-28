use super::*;

fn moved(x: f32) -> Transform {
    Transform { translation: Vec3::new(x, 0.0, 0.0), ..Transform::IDENTITY }
}

#[test]
fn a_child_moves_with_its_parent() {
    let mut scene = Scene::new();
    let parent = scene.add("parent", ObjectKind::Empty, moved(2.0));
    let child = scene.add("child", ObjectKind::Empty, moved(1.0));
    let alone = scene.world_matrix(child).unwrap().transform_point3(Vec3::ZERO);
    scene.set_parent(child, Some(parent)).unwrap();
    let parented = scene.world_matrix(child).unwrap().transform_point3(Vec3::ZERO);
    assert!(parented.x > alone.x, "the child should move with its parent: {alone} then {parented}");
}

#[test]
fn parenting_that_would_make_a_loop_is_refused() {
    let mut scene = Scene::new();
    let a = scene.add("a", ObjectKind::Empty, Transform::IDENTITY);
    let b = scene.add("b", ObjectKind::Empty, Transform::IDENTITY);
    scene.set_parent(b, Some(a)).unwrap();
    assert!(matches!(scene.set_parent(a, Some(b)), Err(SceneError::Cycle { .. })));
    assert!(matches!(scene.set_parent(a, Some(a)), Err(SceneError::Cycle { .. })));
    assert_eq!(scene.get(a).unwrap().parent, None, "a refused change leaves the scene as it was");
}

#[test]
fn removing_an_object_keeps_its_children_in_the_scene() {
    let mut scene = Scene::new();
    let top = scene.add("top", ObjectKind::Empty, Transform::IDENTITY);
    let middle = scene.add("middle", ObjectKind::Empty, Transform::IDENTITY);
    let leaf = scene.add("leaf", ObjectKind::Empty, Transform::IDENTITY);
    scene.set_parent(middle, Some(top)).unwrap();
    scene.set_parent(leaf, Some(middle)).unwrap();
    scene.remove(middle).unwrap();
    assert_eq!(scene.get(leaf).unwrap().parent, Some(top));
}

#[test]
fn ids_are_not_reused_after_a_delete() {
    let mut scene = Scene::new();
    let first = scene.add("first", ObjectKind::Empty, Transform::IDENTITY);
    scene.remove(first).unwrap();
    let second = scene.add("second", ObjectKind::Empty, Transform::IDENTITY);
    assert_ne!(first, second);
}
