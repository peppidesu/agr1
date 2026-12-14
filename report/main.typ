#import "template.typ": acmart, appendix

#show: acmart.with(
  title: [Comparison of Acceleration Structures in Raytracing],
  short-title: [A Physically Based Raytracer in Rust],
  authors: (
    (name: "Pepijn Bakker", affiliation: [Utrecht University], email: "2024713"),
    (name: "Kevin Roos", affiliation: [Utrecht University], email: "5851548"),
  ),
  conference: [Advanced Graphics, 2026],
  teaser: [
    #figure(
      image("figures/hero.png", width: 65%),
      caption: [
        The bathroom scene (592,188 primitives) rendered with our raytracer at 2048 samples
        per pixel and up to 8 bounces, lit only by its emissive surfaces.
      ],
    ) <fig:hero>
  ],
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

The construction algorithm uses an SAH algorithm for deciding the split planes. Unlike the binned SAH approach used by BVH construction, we consider both edges of every primitive's bounding box along each axis as split candidates, and selects the split with the lowest SAH cost.

One immediate downside of kD-trees is that primitives may belong to multiple leaf nodes, unlike in a BVH. This means there is no ordering of primitives where each leaf node's children are contiguous in memory, unless we accept duplicating primitives or use a seperate indexing table like we do here.

== Octree <sec:octree>
We also implemented an octree acceleration structure. In an octree, the bounding boxes are recursively subdivided into 8 segments (like a 2x2x2 Rubiks cube). Each leaf node is supposed to have very few primitives - we chose a maximum of four primitives per leaf. By subdividing the bounding box in this way, the renderer does not look at primitives that are not in nodes visited by the ray, reducing the number of intersection tests.

Our implementation differs slightly from a traditional octree. Instead of using bounding boxes for child nodes that are exactly half the size of the parent node in each dimension, we use a union on the primitives in the child node, and propagate that to the parent node, which does a union on each of its children nodes' bounding boxes. This ensures node bounding boxes are tighter, eliminating empty space and preventing intersection tests.

We were also not able to use a standard octree data structure that uses recusion. This is because WGSL doesn't support this. Therefore, we implemented our octree as a linear octree. In this type of data structure, the nodes are flattened into an array, which is sent to the GPU. On the GPU, it traverses nodes using a stack of indices into that array. Always starting at the root node (first item in array), it then goes through each child, adding it to the stack if the ray intersects that node. If it finds a leaf node (node containing >0 primitives), it performs an intersection test on that primitive.

== Metrics <sec:metrics>
To compare the acceleration structures independently of hardware and implementation details, we measure the number of traversal steps and intersection tests per ray. During rendering, each pixel records its own ray count, total number of intersection tests, and total number of traversal steps. The final metrics are then accumulated from this per-pixel data on the CPU. As a bonus, the per-pixel data also allows us to generate heatmaps for each metric, which show where in the scene each structure performs well or poorly.

We did not end up comparing the execution time of different renders, which makes it difficult to quantify gains that do not show up in these counts, such as those from cache-optimized data representation.

= Results and discussion <sec:results>
// Todo: add actual metrics
== Acceleration structure build times <sec:acceleration_structure_build_times>
This table shows the average build time of each acceleration structure before its sent to the shader. For the random_Xk scenes, it generates $X times 1000$ random triangles per sample. For each acceleration structure, we took 100 samples for random_8k, random_16k and bunny; for the others we took 10 samples.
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

Octree construction is the clear winner here, being around 3-5x faster than BVH construction. kD-tree construction on the contrary is painfully slow.

The latter can be explained by the naive construction method used. Because the candidate edges are recomputed and re-sorted at every node, the construction ends up being $O(n log^2 n)$, considerably slower than the $O(n log n)$ BVH algorithm. There exists a faster algorithm by #cite(<wald2006kdtree>, form: "prose") that is $O(n log n)$, and @pharr2018pbrt also cites this in the further reading section of chapter 4. Even then, it also points out that in general, kD-tree construction is much slower than BVH construction, especially when "perfect splits" are used.

== Traversal, intersection tests and trace time
#let results = csv("data/accel_results.csv", row-type: dictionary)
#let accel-name = ("bvh": [BVH], "kd-tree": [kD-tree], "octree": [Octree])
#let camera-name = ("file": [Default], "top": [Top], "window": [Window])
// Fixed number of decimals, so the columns line up (31.0, not 31).
#let fmt(value, digits: 1) = {
  let scaled = str(int(calc.round(float(value) * calc.pow(10, digits))))
  let padded = "0" * calc.max(0, digits + 1 - scaled.len()) + scaled
  padded.slice(0, padded.len() - digits) + "." + padded.slice(padded.len() - digits)
}

#figure(
  placement: auto,
  scope: "parent",
  table(
    columns: 8,
    align: (left, left) + (right,) * 6,
    table.hline(),
    table.header(
      table.cell(rowspan: 2, align: bottom)[*Camera*],
      table.cell(rowspan: 2, align: bottom)[*Structure*],
      table.cell(colspan: 2, align: center)[*Trace time*],
      table.cell(colspan: 2, align: center)[*Primary rays*],
      table.cell(colspan: 2, align: center)[*Bounced rays*],
      [*Total (s)*], [*Per ray (ns)*],
      [*Steps*], [*Tests*],
      [*Steps*], [*Tests*],
    ),
    table.hline(stroke: 0.5pt),
    ..results.enumerate().map(((i, row)) => {
      let first = i == 0 or results.at(i - 1).camera != row.camera
      (
        if first { table.cell(rowspan: 3, camera-name.at(row.camera, default: row.camera)) },
        accel-name.at(row.accel, default: row.accel),
        fmt(row.trace_s), fmt(row.ns_per_ray, digits: 2),
        fmt(row.primary_steps), fmt(row.primary_isects),
        fmt(row.bounce_steps), fmt(row.bounce_isects),
      ).filter(c => c != none)
    }).flatten(),
    table.hline(),
  ),
  caption: [
    Bathroom scene (592k triangles) rendered from 3 camera angles. `Steps` are
    traversal steps (nodes visited) per ray, `Isects` are ray-primitive intersection tests
    per ray. Time per ray = total trace time / every traced ray. Samples = 256, Max bounces = 7.

  ],
) <tab:trace_results>

The tracing metrics gathered for each acceleration structure are shown in @tab:trace_results. It's immediately evident that kD-tree performed the worst overall, being about twice as slow as BVH and requiring up to 11 times more intersections tests per ray. Octree performed about 50% worse, but it instead required more traversal steps, and actually needed consistently less intersection tests per ray than BVH did, by up to 2 times.

Further experimentation with kD-trees revealed that there is still a lot to improve on the current algorithm for kD-tree construction, both in terms of construction speed as well as the quality of the resulting tree. @pharr2018pbrt again points at several other sources for this. For example, one contributor seems to be that big primitives end up in many leaf nodes, resulting in a lot of duplicate checks. @choi2013kdtree attempts to remedy this by storing big primitives in interior nodes instead.

The octree implementation could also have gained most of its speedup from the bounding boxes at each level in the tree, which basically turns it into an 8-wide BVH with median splits on all 3 axes. It would be more fitting to view it as such than as a traditional octree.


= Conclusion <sec:conclusion>
Out of our 3 implementations, BVH is definitely the most practical, with octree showing potential as a solution for situations where construction of a BVH would be too expensive. kD-tree fails to compete in any category due to the naive reference implementation used.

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

== Appendix B: Heatmaps <app:b>
Below are the heatmaps of one of the renders.

// Top of each heatmap colour scale (the bottom is 0), from the `scales.csv` that
// `scripts/compare_accel.py` writes next to `results.csv`.
#let heatmap-scale = (
  csv("data/heatmap_scales.csv", row-type: dictionary).find(row => row.camera == "file")
)

#figure(
  placement: auto,
  scope: "parent",
  layout(size => {
    let label(body) = text(size: 8pt, body)
    let label-width = 1em
    let key-width = 3.6cm
    let gutter = 0.6em
    // The image is two rows of three 4:3 panels: 2416 x 1208 px, so half as tall as wide.
    let image-width = size.width - label-width - key-width - 2 * gutter
    let image-height = image-width / 2
    grid(
      columns: (label-width, image-width, key-width),
      column-gutter: gutter,
      row-gutter: 0.4em,
      align: center + horizon,
      // Column titles over the three panels of the image.
      [], grid(columns: (1fr,) * 3, label[BVH], label[kD-tree], label[Octree]), [],
      // Row titles beside the two rows of the image.
      grid(
        rows: (image-height / 2,) * 2,
        align: center + horizon,
        rotate(-90deg, reflow: true, label[Traversal steps]),
        rotate(-90deg, reflow: true, label[Intersection tests]),
      ),
      image("figures/heatmaps_file.png", width: image-width),
      // Colour key (primary along x, bounced along y), with each scale's range below it.
      {
        let small(body) = text(size: 7pt, body)
        let key-size = 1.8cm
        let range(metric) = small[0--#heatmap-scale.at(metric)]
        stack(
          dir: ttb,
          spacing: 0.8em,
          grid(
            columns: (auto, key-size),
            column-gutter: 0.3em,
            row-gutter: 0.3em,
            align: center + horizon,
            rotate(-90deg, reflow: true, label[Bounced $->$]),
            image("figures/heatmap_legend.png", width: key-size),
            [], label[Primary $->$],
          ),
          table(
            columns: 3,
            stroke: none,
            inset: (x: 0.3em, y: 0.2em),
            align: (left, right, right),
            table.header([], small[*Steps*], small[*Tests*]),
            table.hline(stroke: 0.4pt),
            small[Primary], range("primary-traversal-steps"), range("primary-isect-checks"),
            small[Bounced], range("bounce-traversal-steps"), range("bounce-isect-checks"),
          ),
        )
      },
    )
  }),
  caption: [
    Per-pixel heatmaps of the default camera of #ref(<tab:trace_results>). Each heatmap
    shows primary rays in blue and bounced rays in orange, added together: a pixel that
    is high in both is white, one that is low in both is black. All three structures share
    one colour scale per quantity, running from 0 to the 99.5th percentile over all three
    structures' pixels; the table under the key on the right
    gives each scale's range, in traversal steps and intersection tests per ray. Brighter pixels are clipped.
  ],
) <fig:heatmaps>
