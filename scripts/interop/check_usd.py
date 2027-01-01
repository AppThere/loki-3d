"""Opens each USD file with Pixar's own USD library, the one usdview reads files with, and fails on anything wrong.

Each file must open, pass every stage validator the library ships with no errors, name a default prim, say its up
axis and units, and hold at least one mesh with faces. A file named material.* must also bind its mesh to a material.
"""

import sys

from pxr import Usd, UsdGeom, UsdShade, UsdValidation


def check(path, context):
    problems = []
    stage = Usd.Stage.Open(path)
    if stage is None:
        return [f"{path}: Pixar's library couldn't open it"]
    for error in context.Validate(stage):
        if error.GetType() == UsdValidation.ValidationErrorType.Error:
            problems.append(f"{path}: {error.GetName()}: {error.GetMessage()}")
    if not stage.GetDefaultPrim():
        problems.append(f"{path}: no default prim")
    print(f"{path}: up {UsdGeom.GetStageUpAxis(stage)}, {UsdGeom.GetStageMetersPerUnit(stage)} metres per unit")
    cache = UsdGeom.XformCache()
    meshes = 0
    bound = 0
    for prim in stage.Traverse():
        line = f"  {prim.GetPath()} {prim.GetTypeName()}"
        if prim.IsA(UsdGeom.Xformable):
            line += f" at {tuple(round(v, 4) for v in cache.GetLocalToWorldTransform(prim).ExtractTranslation())}"
        if prim.IsA(UsdGeom.Mesh):
            faces = UsdGeom.Mesh(prim).GetFaceVertexCountsAttr().Get() or []
            material, _ = UsdShade.MaterialBindingAPI(prim).ComputeBoundMaterial()
            line += f", {len(faces)} faces, material {material.GetPath() if material else 'none'}"
            if len(faces) > 0:
                meshes += 1
            if material:
                bound += 1
        print(line)
    if meshes == 0:
        problems.append(f"{path}: no mesh with faces")
    if path.rsplit("/", 1)[-1].startswith("material.") and bound == 0:
        problems.append(f"{path}: the mesh lost its material")
    return problems


def main():
    if len(sys.argv) < 2:
        sys.exit("name the USD files to check")
    validators = UsdValidation.ValidationRegistry().GetOrLoadAllValidators()
    context = UsdValidation.ValidationContext(validators)
    problems = [p for path in sys.argv[1:] for p in check(path, context)]
    for p in problems:
        print(f"FAILED {p}")
    sys.exit(1 if problems else 0)


main()
