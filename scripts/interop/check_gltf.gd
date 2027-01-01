# Opens each GLB with Godot's own glTF importer and fails on anything wrong: each file must read, make a scene, and
# hold at least one mesh with triangles. Run by scripts/interop.sh:
# godot --headless --path <empty project> --script check_gltf.gd -- <files>
extends SceneTree


func _init() -> void:
	var paths := OS.get_cmdline_user_args()
	if paths.is_empty():
		printerr("name the GLB files to check")
		quit(1)
		return
	var failed := false
	for path in paths:
		if not check(path):
			failed = true
	quit(1 if failed else 0)


func check(path: String) -> bool:
	var document := GLTFDocument.new()
	var state := GLTFState.new()
	var error := document.append_from_file(path, state)
	if error != OK:
		printerr("FAILED %s: Godot couldn't read it (%s)" % [path, error_string(error)])
		return false
	var root := document.generate_scene(state)
	if root == null:
		printerr("FAILED %s: Godot read it but couldn't make a scene from it" % path)
		return false
	var meshes := root.find_children("*", "MeshInstance3D", true, false)
	print("%s: %d nodes, %d meshes" % [path, state.get_nodes().size(), meshes.size()])
	var with_triangles := 0
	for node in meshes:
		var instance := node as MeshInstance3D
		var triangles := 0
		if instance.mesh != null:
			for surface in instance.mesh.get_surface_count():
				var arrays := instance.mesh.surface_get_arrays(surface)
				var indices: PackedInt32Array = arrays[Mesh.ARRAY_INDEX]
				var points: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
				triangles += (indices.size() if indices.size() > 0 else points.size()) / 3
		if triangles > 0:
			with_triangles += 1
		print("  %s at %s, %d triangles" % [instance.name, placed(instance, root).origin, triangles])
	root.free()
	if with_triangles == 0:
		printerr("FAILED %s: no mesh with triangles" % path)
		return false
	return true


# Where a node sits in the scene, its parents applied: the scene isn't in the tree, so global_transform can't say.
func placed(node: Node, root: Node) -> Transform3D:
	var transform := Transform3D.IDENTITY
	var at := node
	while at != null and at != root:
		if at is Node3D:
			transform = (at as Node3D).transform * transform
		at = at.get_parent()
	if root is Node3D:
		transform = (root as Node3D).transform * transform
	return transform
