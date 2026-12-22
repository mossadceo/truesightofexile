use super::*;

impl Cache {
    fn anchor_indices(&self) -> [usize; 4] {
        let len = self.snapshot.nodes.len();
        [0, len / 3, len * 2 / 3, len.saturating_sub(1)]
    }

    pub(super) fn anchors(
        &self,
        game: &Game,
        bounds: Bounds,
        projection: Option<&Projection>,
    ) -> [Option<Rect>; 4] {
        self.anchor_indices().map(|index| {
            let widget = self.snapshot.nodes.get(index)?.widget;
            match projection {
                Some(projection) => projection.rect(game, widget),
                None => widget.rect(game, bounds),
            }
        })
    }

    pub(super) fn project(
        &mut self,
        game: &Game,
        bounds: Bounds,
        projection: Option<&Projection>,
        anchors: &[Option<Rect>; 4],
    ) -> BTreeMap<Grid, Rect> {
        #[cfg(feature = "diagnostics")]
        let _perf = crate::atlas_revealer::perf::read_scope("project");
        if let Some(projection) = projection {
            let mut verified = 0;
            let valid = self.geometry_bounds == Some(bounds)
                && self
                    .anchor_indices()
                    .into_iter()
                    .zip(anchors)
                    .all(|(index, actual)| {
                        let predicted = self
                            .geometry
                            .get(index)
                            .copied()
                            .flatten()
                            .map(|geometry| projection.project(geometry));
                        match (predicted, actual) {
                            (Some((p, size)), Some((q, measured))) => {
                                verified += 1;
                                [
                                    p[0] - q[0],
                                    p[1] - q[1],
                                    size[0] - measured[0],
                                    size[1] - measured[1],
                                ]
                                .into_iter()
                                .all(|delta| delta.abs() < 0.5)
                            }
                            (Some(_), None) => false,
                            _ => true,
                        }
                    })
                && verified >= 3;
            self.geometry.resize(self.snapshot.nodes.len(), None);
            for (geometry, node) in self.geometry.iter_mut().zip(&self.snapshot.nodes) {
                if !valid || geometry.is_none() {
                    *geometry = projection.geometry(game, node.widget);
                }
            }
            self.geometry_bounds = Some(bounds);
            return self
                .snapshot
                .nodes
                .iter()
                .zip(&self.geometry)
                .filter_map(|(node, geometry)| {
                    let rect = geometry
                        .map(|geometry| projection.project(geometry))
                        .or_else(|| projection.rect(game, node.widget))?;
                    Some((node.grid, rect))
                })
                .collect();
        }
        self.snapshot
            .nodes
            .iter()
            .filter_map(|node| Some((node.grid, node.widget.rect(game, bounds)?)))
            .collect()
    }
}
#[derive(Clone, Copy)]
pub(super) struct AtlasProjection {
    mean: [f64; 4],
    axes: [[f64; 2]; 2],
}

impl AtlasProjection {
    pub(super) fn project(self, grid: Grid) -> [f64; 2] {
        std::array::from_fn(|i| {
            self.mean[i + 2]
                + self.axes[i][0] * (f64::from(grid[0]) - self.mean[0])
                + self.axes[i][1] * (f64::from(grid[1]) - self.mean[1])
        })
    }
}

pub(super) fn estimate_atlas_projection(
    rects: &BTreeMap<Grid, Rect>,
    bounds: Bounds,
) -> Option<AtlasProjection> {
    let mut anchors: Vec<_> = rects
        .iter()
        .filter_map(|(&grid, &rect)| {
            let [x, y] = center(rect)?;
            (rect.1[0] > 0.0 && (rect.1[0] - rect.1[1]).abs() < rect.1[0] * 0.2).then_some([
                f64::from(grid[0]),
                f64::from(grid[1]),
                f64::from(x),
                f64::from(y),
            ])
        })
        .collect();
    if anchors.len() < 6 {
        return None;
    }
    if anchors.len() > 96 {
        let distance = |p: &[f64; 4]| {
            (p[2] - f64::from(bounds.width) / 2.0).powi(2)
                + (p[3] - f64::from(bounds.height) / 2.0).powi(2)
        };
        anchors.select_nth_unstable_by(96, |a, b| distance(a).total_cmp(&distance(b)));
        anchors.truncate(96);
    }
    let initial = fit_atlas_axes(&anchors)?;
    // Nodes are scattered around their grid coordinates, and some widget centers are outliers.
    let retained = (anchors.len() * 3 / 4).max(6);
    if retained < anchors.len() {
        let residual = |p: &[f64; 4]| {
            let at = initial.project([p[0] as i32, p[1] as i32]);
            (at[0] - p[2]).hypot(at[1] - p[3])
        };
        anchors.select_nth_unstable_by(retained, |a, b| residual(a).total_cmp(&residual(b)));
        anchors.truncate(retained);
    }
    fit_atlas_axes(&anchors).or(Some(initial))
}

fn fit_atlas_axes(anchors: &[[f64; 4]]) -> Option<AtlasProjection> {
    let count = anchors.len() as f64;
    let mean: [f64; 4] =
        std::array::from_fn(|i| anchors.iter().map(|anchor| anchor[i]).sum::<f64>() / count);
    // Fit the local axes from screen observations so pan, zoom and axis orientation come from the client.
    let covariance = |a: usize, b: usize| {
        anchors
            .iter()
            .map(|p| (p[a] - mean[a]) * (p[b] - mean[b]))
            .sum::<f64>()
    };
    let (xx, xy, yy) = (covariance(0, 0), covariance(0, 1), covariance(1, 1));
    let determinant = xx * yy - xy * xy;
    if determinant <= (xx * yy * 0.02).max(0.0) {
        return None;
    }
    let axes: [[f64; 2]; 2] = [2, 3].map(|i| {
        let (x, y) = (covariance(0, i), covariance(1, i));
        [
            (yy * x - xy * y) / determinant,
            (xx * y - xy * x) / determinant,
        ]
    });
    let pitch = axes[0][0]
        .hypot(axes[1][0])
        .min(axes[0][1].hypot(axes[1][1]));
    if pitch < 1.0
        || (axes[0][0] * axes[1][1] - axes[0][1] * axes[1][0]).abs() < pitch * pitch * 0.1
    {
        return None;
    }
    Some(AtlasProjection { mean, axes })
}

pub(super) fn center((position, size): Rect) -> Option<Screen> {
    let xy = [position[0] + size[0] * 0.5, position[1] + size[1] * 0.5];
    xy.iter()
        .all(|&v| v.abs() < 1_000_000.0)
        .then(|| xy.map(|v| v.round() as i32))
}
