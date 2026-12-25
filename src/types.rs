//! Geometry passed between phases. Points, y down, ranks run top to bottom.

pub type Pt = (f64, f64);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RankKind {
    Same,
    Min,
    Source,
    Max,
    Sink,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Splines {
    #[default]
    Curved,
    Polyline,
    Line,
    Ortho,
    None,
}

/// Where an edge attaches, relative to the node centre. `side` is the outward direction
/// (e.g. `(0.0, 1.0)` for a south port), or `None` if the edge may leave anywhere.
#[derive(Clone, Copy, Debug, Default)]
pub struct Port {
    pub at: Pt,
    pub side: Option<Pt>,
}

impl Port {
    pub fn faces_left(&self) -> bool {
        self.side.is_some_and(|d| d.0 < -0.1)
    }
}

#[derive(Clone, Debug)]
pub struct EdgeIn {
    pub tail: usize,
    pub head: usize,
    pub weight: i64,
    pub minlen: i64,
    /// False for `constraint=false`: ignored by ranking.
    pub constraint: bool,
    pub tail_port: Port,
    pub head_port: Port,
    pub label: Option<(f64, f64)>,
}

impl EdgeIn {
    /// Whether a self-loop goes on the left of its node.
    pub fn loops_left(&self) -> bool {
        [&self.tail_port, &self.head_port].iter().all(|p| p.faces_left())
    }
}

#[derive(Clone, Debug)]
pub struct ClusterIn {
    /// Parents come before children.
    pub parent: Option<usize>,
    /// Space between the content and the border: left, top, right, bottom. Holds the label.
    pub pad: [f64; 4],
    /// The border is at least this wide (0 without a label).
    pub min_width: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Input {
    /// Width and height.
    pub nodes: Vec<(f64, f64)>,
    /// Whether a node leaves the corners of its box empty: nothing is beyond 60% of its half width
    /// and 80% of its half height, or the reverse, as for an ellipse. Missing means no.
    pub round: Vec<bool>,
    /// Innermost cluster of each node.
    pub cluster_of: Vec<Option<usize>>,
    pub edges: Vec<EdgeIn>,
    pub clusters: Vec<ClusterIn>,
    pub rank_sets: Vec<(RankKind, Vec<usize>)>,
    pub nodesep: f64,
    pub ranksep: f64,
    pub splines: Splines,
    /// Height over width to stretch the drawing to.
    pub ratio: Option<f64>,
}

#[derive(Clone, Debug, Default)]
pub struct Layout {
    /// Node centres.
    pub nodes: Vec<Pt>,
    /// Cubic Bezier control points (3k+1), tail to head, ending at the ports (unclipped).
    /// Empty for `Splines::None`.
    pub edges: Vec<Vec<Pt>>,
    /// Label centres.
    pub labels: Vec<Option<Pt>>,
    /// Top-left and bottom-right.
    pub clusters: Vec<(Pt, Pt)>,
    pub size: Pt,
}

/// What a layer slot holds. Indices are into `Input`. An edge runs through the centre of its
/// `Label` vertex; the label itself is centred between the vertex's left and right extents.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Node(u32),
    Bend(u32),
    Label(u32),
    Spine(u32),
}

#[derive(Clone, Copy, Debug)]
pub struct Vertex {
    pub kind: Kind,
    pub rank: u32,
    /// Extent either side of the centre (self-loops widen `right`).
    pub left: f64,
    pub right: f64,
    /// Innermost cluster.
    pub cluster: Option<u32>,
}

/// Joins vertices on consecutive ranks; `d*` are port x offsets. `count` is the number of input
/// edges drawn along it (0 for links that only hold clusters together).
#[derive(Clone, Copy, Debug)]
pub struct Link {
    pub upper: u32,
    pub lower: u32,
    pub weight: i64,
    pub count: u32,
    pub du: f64,
    pub dl: f64,
}

/// The proper layered graph: every link spans exactly one rank.
#[derive(Clone, Debug, Default)]
pub struct Layers {
    pub verts: Vec<Vertex>,
    pub links: Vec<Link>,
    /// Vertices of each rank, left to right. Set by `order`.
    pub ranks: Vec<Vec<u32>>,
    /// `gaps[r]`: ranks between layer `r` and `r + 1`; ranks without a node or label have no layer.
    /// Counted in half ranks if `layers::halved(input)`.
    pub gaps: Vec<u32>,
    /// Vertices an edge visits, top to bottom. One entry for self-loops, tail and head for flat
    /// edges (a flat label's vertex sits one half rank above, linked to both ends).
    /// Parallel edges share the same path.
    pub paths: Vec<Vec<u32>>,
}
