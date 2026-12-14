#import "template.typ": acmart

#show: acmart.with(
  title: [Comparison of Acceleration Structures in Raytracing],
  short-title: [A Physically Based Raytracer in Rust],
  authors: (
    (name: "Pepijn Bakker", affiliation: [Utrecht University], email: "2024713"),
    (name: "Kevin Roos", affiliation: [Utrecht University], email: "5851548"),
  ),
  conference: [Advanced Graphics, 2026],
  abstract: [
    Raytracing is widely used in computer graphics and loved for its realistic results, but it has always been plagued by how demanding it is. Acceleration structures are a common type of optimization that reduces the number of intersection checks by building an object or space hierarchy. In this report, we summarize our process and findings of comparing three such acceleration structures: Bounded Volume Hierarchy (BVH), kD-trees, and octrees. We used `tchauffi/rust-raytracer` as our starting point for implementation. We used construction time, traversal steps and intersection checks. We found that our implementations of kD-trees and octrees result in lower frames per second than BVH, but kD-trees has a big difference in construction speed, at least partly because of an unoptimal algorithm.
  ],
)

= AI disclosure <sec:ai>
We have used large language models (LLMs) to aid in code implementation, as follows:
- Loading GLTF scenes
- Emissive materials and per-triangle material assignment, to support these GLTF scenes
- Fixed several rendering inaccuracies (double srgb tonemapping, backfaces rendered incorrectly)
- Refactoring the code to encapsulate the BVH logic for easier implementation of the other acceleration structures
- Script for quickly generating repeatable experiment data
- Heatmap generation
- Finding and fixing bug in octree implementation
- Other minor QoL changes

We also used it to create a Typst template for this report. The report, kD-tree/octree construction and traversal, and metric collection in the shader, were all done by hand, using AI only as an advisory tool and to aid in research.

= Introduction <sec:intro>


= Method

== BVH
BVH was already implemented.

== kD-trees
_kD-trees here_

== Octrees
We implemented an octree data structure. In an octree is are the bounding boxes recursively subdivided into 8 segments (like a 2x2x2 Rubiks cube). Each leaf node is supposed to have very few primitives. We chose a maximum of four primitives per leaf. By subdividing the bounding box in this way, the renderer does not look at primitives that are not in nodes visited by the ray, massively reducing intersection tests.

Our implementation differs slightly from a traditional octree. Instead of using bounding boxes for child nodes that are exactly half the size of the parent node in each dimension, we use a union on the primitives in the child node, and propagate that to the parent node, which does a union on each of its children nodes' bounding boxes. This ensures node bounding boxes are tighter, eliminating empty space and preventing intersection tests.

== Materials
#lorem(60)

```rust
fn reflect(v: Vec3, n: Vec3) -> Vec3 {
    v - 2.0 * v.dot(n) * n
}
```

= Results
#figure(
  rect(width: 100%, height: 9em, fill: luma(230)),
  caption: [Placeholder render. Put images in `report/figures/` and use `image("figures/...")`.],
) <fig:render>

@fig:render shows a render; @tab:timings lists build and render times.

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



= Conclusion


#bibliography("refs.bib")
