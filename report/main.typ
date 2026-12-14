#import "template.typ": acmart, appendix

#show: acmart.with(
  title: [Comparison of Acceleration Structures in Raytracing],
  short-title: [A Physically Based Raytracer in Rust],
  authors: (
    (name: "Pepijn Bakker", affiliation: [Utrecht University], email: "2024713"),
    (name: "Kevin Roos", affiliation: [Utrecht University], email: "5851548"),
  ),
  conference: [Advanced Graphics, 2026],
  abstract: [
    Raytracing is widely used in computer graphics and loved for its realistic results, but it has always been plagued by how demanding it is. Acceleration structures are a common type of optimization that reduces the number of intersection checks by building an object or space hierarchy. In this report, we summarize our process and findings of comparing three such acceleration structures: Bounded Volume Hierarchy (BVH), kD-trees, and octrees. We used #link("https://github.com/tchauffi/rust-raytracer", `rust-raytracer`) by #cite(<original_raytracer>, form:"author") as our starting point for implementation. We used construction time, traversal steps and intersection checks. We found that our implementations of kD-trees and octrees result in lower frames per second than BVH, but kD-trees has a big difference in construction speed, at least partly because of an unoptimal algorithm.
  ],
)

= AI disclosure <sec:ai>
We have used large language models (LLMs) to aid in code implementation, as follows:
- Loading glTF scenes
- Emissive materials and per-triangle material assignment, to support these glTF scenes
- Fixed several rendering inaccuracies (double srgb tonemapping, backfaces rendered incorrectly)
- Refactoring the code to encapsulate the BVH logic for easier implementation of the other acceleration structures
- Script for quickly generating repeatable experiment data
- Heatmap generation
- Finding and fixing bug in octree implementation
- Other minor QoL changes

We also used it to create a Typst template for this report. This report, kD-tree/octree construction and traversal, and metric collection in the shader, were all done by hand, using AI only as an advisory tool and to aid in research.

= Introduction <sec:intro>

= Methods <sec:methods>

We decided to use `rust-raytracer` by Thibaut Chauffier as a baseline implementation. This already had a working Bounded Volume Hierarchy (BVH) implementation that we could test against. The BVH is built top-down using the binned surface area heuristic (SAH) with 12 bins, where each triangle is assigned to a bin based on its centroid.

However, the BVH was constructed per mesh, and since the renderer only ever loaded a single mesh, it was never designed to handle a scene made up of multiple objects. We changed this so that a single global BVH is built over all triangles in the scene, which makes it directly comparable to the other acceleration structures.

To benchmark the acceleration structures on realistic workloads, we looked at scenes from the `gltf-research-scenes` collection @gltfresearchscenes. glTF is a standardized and portable format, making it easy to find scenes from various sources and load them in. So we extended the raytracer to correctly load at least one of these scenes (since glTF has numerous extensions). This included support for textures, per-triangle materials, emissive materials, clearcoat, and partially transmissive materials.

This exposed two rendering errors: First, when a ray hit the back side of a triangle, the shading normal provided by the model pointed away from the incoming ray, causing the hemisphere to be sampled on the wrong side; the scene we picked contained several situations where this produced visible artifacts. Second, the shader always converted its output from linear to sRGB color space, even when the render surface already performed this conversion, resulting in a double gamma correction.

We fixed both bugs, added several command-line options to the headless renderer so that we could easily script reproducable experiments, and we encapsulated the BVH code behind a common interface, allowing us to add new acceleration structures and switch between them more easily.

== kD-tree <sec:kd-tree>
Our kD-tree follows the approach described in chapter 4.4 @pharr2018pbrt. It utilizes a compact representation where each node only takes up 16 bytes, and nodes with multiple primitives index into a table of indices that then index to the primitives buffer. This way of storing the kD-tree without pointers is particularly beneficial on the GPU, where dynamically sized nodes and pointers are problematic and uploading data is often a bottleneck.

The construction algorithm uses an SAH algorithm for deciding the split planes. Unlike the binned SAH approach used by BVH construction, we consider both edges of every primitive's bounding box along each axis as split candidates, and selects the split with the lowest SAH cost. Because the candidate edges are recomputed and re-sorted at every node, this construction is $O(n^2)$, considerably slower than the $O(n log n)$ BVH algorithm. There exists a faster algorithm by #cite(<wald2006kdtree>, form: "prose") that is $O(n log n)$ that we did not end up implementing. The `ray_kdtree` crate implements this faster algorithm, but it does not expose the resulting tree structure, which makes it unusable for uploading to the GPU.

kD-trees also immediately present a downside in how well they can be represented in memory. Primitives may belong to multiple leaf nodes, unlike in a BVH. This means there is no ordering of primitives where each leaf node's children are contiguous in memory, unless we accept duplicating primitives or use a seperate indexing table like we do here.

== Octree <sec:octree>
We also implemented an octree acceleration structure. In an octree, the bounding boxes are recursively subdivided into 8 segments (like a 2x2x2 Rubiks cube). Each leaf node is supposed to have very few primitives - we chose a maximum of four primitives per leaf. By subdividing the bounding box in this way, the renderer does not look at primitives that are not in nodes visited by the ray, reducing the number of intersection tests.

Our implementation differs slightly from a traditional octree. Instead of using bounding boxes for child nodes that are exactly half the size of the parent node in each dimension, we use a union on the primitives in the child node, and propagate that to the parent node, which does a union on each of its children nodes' bounding boxes. This ensures node bounding boxes are tighter, eliminating empty space and preventing intersection tests.

We were also not able to use a standard octree data structure that uses recusion. This is because WGSL doesn't support this. Therefore, we implemented our octree as a linear octree. In this type of data structure, the nodes are flattened into an array, which is sent to the GPU. On the GPU, it traverses nodes using a stack of indices into that array. Always starting at the root node (first item in array), it then goes through each child, adding it to the stack if the ray intersects that node. If it finds a leaf node (node containing >0 primitives), it performs an intersection test on that primitive.

== Metrics <sec:metrics>
To compare the acceleration structures independently of hardware and implementation details, we measure the number of traversal steps and intersection tests per ray. During rendering, each pixel records its own ray count, total number of intersection tests, and total number of traversal steps. The final metrics are then accumulated from this per-pixel data on the CPU. As a bonus, the per-pixel data also allows us to generate heatmaps for each metric, which show where in the scene each structure performs well or poorly.

We did not end up comparing the execution time of different renders, which makes it difficult to quantify gains that do not show up in these counts, such as those from cache-optimized data representation.

= Results <sec:results>
// Todo: add actual metrics
== Acceleration structure build times <sec:acceleration_structure_build_times>
This table shows the average build time of each acceleration structure before its sent to the shader. For the random_Xk scenes, it generates Xk random triangles per sample. For each acceleration structure, we took 100 samples for random_8k, random_16k and bunny; for the others we took 10 samples.
\
\
_This build data was collected on a device with an AMD Ryzen 5800H CPU and an AMD RX 6500M dGPU running Windows 11 26H2._

#figure(
  table(
    columns: 4,
    align: (left, right, right, right),
    table.hline(),
    table.header[*Scene*][*Octree*][*BVH*][*kD-tree*],
    table.hline(stroke: 0.5pt),
    [random_8k],       [0.8325], [3.8989], [14.243],
    [random_16k],      [2.3445], [9.5097], [33.093],
    [random_32k],      [7.2913], [20.568], [68.256],
    [random_64k],      [16.317], [42.983], [146.08],
    [random_128k],     [30.411], [99.321], [300.01],
    [bunny],           [0.6511], [2.1837], [20.299],
    [cornell_caustic], [24.422], [77.074], [618.75],
    [bathroom],        [161.20], [458.80], [4078.8],
    table.hline(),
  ),
  caption: [Acceleration structure builder build times (in ms)],
) <tab:acceleration_structure_build_times>

==

#figure(
  table(
    columns: 3,
    align: (left, right, right),
    table.hline(),
    table.header[*Scene*][*Build (ms)*][*Render (s)*],
    table.hline(stroke: 0.5pt),
    [Cornell box], [1.2], [4.8],
    [Bathroom], [38.0], [61.3],
    table.hline(),
  ),
  caption: [Acceleration structure build and render times.],
) <tab:timings>



= Conclusion <sec:conclusion>

== Build times <sec:build_times>
If we look at the acceleration build times in #ref(<tab:acceleration_structure_build_times>), we see that octree is the clear winner, followed by BVH and kD-tree.

= Work division <sec:work_division>
- Pepijn: refactored code from original raytracer, implemented kD-tree, worked on the report.
- Kevin: implemented octree, worked on the report.

#bibliography("refs.bib")

#show: appendix
== Appendix A: Images <app:a>

We added some images here that show the heatmaps of the amount of traversal steps and intersection tests for every acceleration structure.

#figure(
  image("images/BVH_TSpPR.png", width: 80%),
  caption: [BVH: Traversal Steps per Primary Ray],
) <fig:BVH_TSpPR>
#figure(
  image("images/BVH_TSpBR.png", width: 80%),
  caption: [BVH: Traversal Steps per Bounced Ray],
) <fig:BVH_TSpBR>
#figure(
  image("images/BVH_ITpPR.png", width: 80%),
  caption: [BVH: Intersection Tests per Primary Ray],
) <fig:BVH_ITpPR>
#figure(
  image("images/BVH_ITpBR.png", width: 80%),
  caption: [BVH: Intersection Tests per Bounced Ray],
) <fig:BVH_ITpBR>

#figure(
  image("images/kD-tree_TSpPR.png", width: 80%),
  caption: [kD-tree: Traversal Steps per Primary Ray],
) <fig:kD-tree_TSpPR>
#figure(
  image("images/kD-tree_TSpBR.png", width: 80%),
  caption: [kD-tree: Traversal Steps per Bounced Ray],
) <fig:kD-tree_TSpBR>
#figure(
  image("images/kD-tree_ITpPR.png", width: 80%),
  caption: [kD-tree: Intersection Tests per Primary Ray],
) <fig:kD-tree_ITpPR>
#figure(
  image("images/kD-tree_ITpBR.png", width: 80%),
  caption: [kD-tree: Intersection Tests per Bounced Ray],
) <fig:kD-tree_ITpBR>

#figure(
  image("images/octree_TSpPR.png", width: 80%),
  caption: [Octree: Traversal Steps per Primary Ray],
) <fig:octree_TSpPR>
#figure(
  image("images/octree_TSpBR.png", width: 80%),
  caption: [Octree: Traversal Steps per Bounced Ray],
) <fig:octree_TSpBR>
#figure(
  image("images/octree_ITpPR.png", width: 80%),
  caption: [Octree: Intersection Tests per Primary Ray],
) <fig:octree_ITpPR>
#figure(
  image("images/octree_ITpBR.png", width: 80%),
  caption: [Octree: Intersection Tests per Bounced Ray],
) <fig:octree_ITpBR>
