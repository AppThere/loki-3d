// A thin C binding over OpenSubdiv's CPU refiner (Far), for the Rust side in lib.rs. Only what Loki 3D uses is here:
// uniform Catmull-Clark refinement of a polygon cage with creased edges, and the library's version. No C++ exception
// crosses this boundary: every function catches them and answers an error code.
//
// Written for Loki 3D from OpenSubdiv's public headers and documentation.

#include <cstdint>
#include <memory>
#include <new>
#include <vector>

#include "opensubdiv/far/error.h"
#include "opensubdiv/far/primvarRefiner.h"
#include "opensubdiv/far/topologyDescriptor.h"
#include "opensubdiv/far/topologyRefinerFactory.h"
#include "opensubdiv/version.h"

using namespace OpenSubdiv;

namespace {

// A point as Far's PrimvarRefiner interpolates it.
struct Point {
    float p[3];
    void Clear(void * = nullptr) { p[0] = p[1] = p[2] = 0.0f; }
    void AddWithWeight(Point const &src, float weight) {
        p[0] += weight * src.p[0];
        p[1] += weight * src.p[1];
        p[2] += weight * src.p[2];
    }
};

// Far reports bad topology through a global callback that prints to stderr by default; the caller gets an error code
// instead, so the message is dropped.
void quiet(Far::ErrorType, const char *) {}

}  // namespace

extern "C" {

// The refined mesh: its points, and its faces as sizes and vertex indices.
struct l3d_osd_mesh {
    std::vector<float> positions;
    std::vector<int32_t> face_sizes;
    std::vector<int32_t> face_indices;
};

// OpenSubdiv's version as a number: 30700 for 3.7.0.
int32_t l3d_osd_version(void) { return OPENSUBDIV_VERSION_NUMBER; }

// Refines a cage `level` times with Catmull-Clark, boundaries kept sharp along edges and at corners. `positions` holds
// three floats per vertex; face f has face_sizes[f] vertices, listed in order in face_indices. Crease i is the edge
// between crease_pairs[2i] and crease_pairs[2i+1] with sharpness crease_weights[i]. The caller has checked every count
// and index. On success, *out holds a mesh to free with l3d_osd_mesh_free, and the answer is 0; -1 means OpenSubdiv
// refused the topology, -2 that memory ran out, -3 any other failure.
int32_t l3d_osd_refine(
    const float *positions, int32_t vertex_count,
    const int32_t *face_sizes, int32_t face_count,
    const int32_t *face_indices,
    const int32_t *crease_pairs, const float *crease_weights, int32_t crease_count,
    int32_t level, l3d_osd_mesh **out) {
    *out = nullptr;
    try {
        // Set once, the first time: a function's static is made once even with several threads calling.
        static const bool quieted = (Far::SetErrorCallback(quiet), true);
        (void)quieted;

        Far::TopologyDescriptor desc;
        desc.numVertices = vertex_count;
        desc.numFaces = face_count;
        desc.numVertsPerFace = face_sizes;
        desc.vertIndicesPerFace = face_indices;
        desc.numCreases = crease_count;
        desc.creaseVertexIndexPairs = crease_pairs;
        desc.creaseWeights = crease_weights;

        Sdc::Options sdc;
        sdc.SetVtxBoundaryInterpolation(Sdc::Options::VTX_BOUNDARY_EDGE_AND_CORNER);
        using Factory = Far::TopologyRefinerFactory<Far::TopologyDescriptor>;
        Factory::Options options(Sdc::SCHEME_CATMARK, sdc);
        options.validateFullTopology = true;
        std::unique_ptr<Far::TopologyRefiner> refiner(Factory::Create(desc, options));
        if (!refiner) return -1;

        Far::TopologyRefiner::UniformOptions uniform(level);
        uniform.fullTopologyInLastLevel = true;
        refiner->RefineUniform(uniform);

        // Every level's points, one after another, as PrimvarRefiner expects.
        std::vector<Point> points(refiner->GetNumVerticesTotal());
        for (int32_t v = 0; v < vertex_count; v++) {
            points[v].p[0] = positions[3 * v];
            points[v].p[1] = positions[3 * v + 1];
            points[v].p[2] = positions[3 * v + 2];
        }
        Far::PrimvarRefiner primvars(*refiner);
        Point *src = points.data();
        for (int l = 1; l <= level; l++) {
            Point *dst = src + refiner->GetLevel(l - 1).GetNumVertices();
            primvars.Interpolate(l, src, dst);
            src = dst;
        }

        Far::TopologyLevel const &last = refiner->GetLevel(level);
        std::unique_ptr<l3d_osd_mesh> mesh(new l3d_osd_mesh());
        mesh->positions.reserve(3 * static_cast<size_t>(last.GetNumVertices()));
        for (int v = 0; v < last.GetNumVertices(); v++) {
            mesh->positions.insert(mesh->positions.end(), src[v].p, src[v].p + 3);
        }
        mesh->face_sizes.reserve(last.GetNumFaces());
        for (int f = 0; f < last.GetNumFaces(); f++) {
            Far::ConstIndexArray verts = last.GetFaceVertices(f);
            mesh->face_sizes.push_back(verts.size());
            for (int i = 0; i < verts.size(); i++) mesh->face_indices.push_back(verts[i]);
        }
        *out = mesh.release();
        return 0;
    } catch (const std::bad_alloc &) {
        return -2;
    } catch (...) {
        return -3;
    }
}

int32_t l3d_osd_mesh_vertex_count(const l3d_osd_mesh *m) { return static_cast<int32_t>(m->positions.size() / 3); }
const float *l3d_osd_mesh_positions(const l3d_osd_mesh *m) { return m->positions.data(); }
int32_t l3d_osd_mesh_face_count(const l3d_osd_mesh *m) { return static_cast<int32_t>(m->face_sizes.size()); }
const int32_t *l3d_osd_mesh_face_sizes(const l3d_osd_mesh *m) { return m->face_sizes.data(); }
int32_t l3d_osd_mesh_index_count(const l3d_osd_mesh *m) { return static_cast<int32_t>(m->face_indices.size()); }
const int32_t *l3d_osd_mesh_face_indices(const l3d_osd_mesh *m) { return m->face_indices.data(); }
void l3d_osd_mesh_free(l3d_osd_mesh *m) { delete m; }

}  // extern "C"
