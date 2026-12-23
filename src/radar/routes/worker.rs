//! A worker retains the search buffers for one terrain grid. Every request
//! owns its reply channel. Dropping the job also cancels the unsent targets.
use super::{Cache, Grid, Route, RouteBatch, RouteJob, RouteSet, Target, distance};
use crate::{
    game::Position,
    navigation::{self, RouteSearch},
};
use std::{
    collections::HashSet,
    sync::{Arc, Weak, mpsc},
    time::{Duration, Instant},
};

pub(super) struct Request {
    pub player: Position,
    pub targets: Vec<Target>,
    pub doors: HashSet<[usize; 2]>,
    pub cached: Cache,
    pub budget: Duration,
    pub smooth: bool,
    pub reuse: usize,
}

struct Work {
    request: Request,
    active: Weak<[usize]>,
    reply: mpsc::Sender<RouteBatch>,
}

#[derive(Default)]
pub(super) struct Worker {
    queue: Option<mpsc::SyncSender<Work>>,
}

impl Worker {
    pub fn submit(&mut self, grid: &Arc<Grid>, request: Request) -> Option<RouteJob> {
        if self.queue.is_none() {
            let (send, incoming) = mpsc::sync_channel::<Work>(1);
            let grid = Arc::clone(grid);
            std::thread::Builder::new()
                .name("Radar routes".into())
                .spawn(move || {
                    let mut search = RouteSearch::default();
                    for work in incoming {
                        work.run(&grid, &mut search);
                    }
                })
                .ok()?;
            self.queue = Some(send);
        }
        let targets = request.targets.iter().map(|t| t.id).collect::<Arc<_>>();
        let (reply, updates) = mpsc::channel();
        let work = Work {
            request,
            active: Arc::downgrade(&targets),
            reply,
        };
        match self.queue.as_ref()?.try_send(work) {
            Ok(()) => Some(RouteJob { targets, updates }),
            // Never make the render thread wait behind cancelled work.
            Err(mpsc::TrySendError::Full(_)) => None,
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.queue = None;
                None
            }
        }
    }
}

impl Work {
    fn run(self, grid: &Grid, search: &mut RouteSearch) {
        let Self {
            request,
            active,
            reply,
        } = self;
        let Request {
            player,
            targets,
            doors,
            cached,
            budget,
            smooth,
            reuse,
        } = request;
        let count = targets.len();
        let selected = targets.first().is_some_and(|t| t.chosen);
        let mut batch = RouteSet::default();
        for Target {
            id,
            position: target,
            color,
            chosen,
        } in targets
        {
            if active.strong_count() == 0 {
                return;
            }
            let share = if count == 1 {
                budget
            } else if chosen {
                budget / 2
            } else if selected {
                budget / 2 / (count as u32 - 1)
            } else {
                budget / count as u32
            };
            let deadline = Instant::now() + share;
            let stop = || active.strong_count() == 0 || Instant::now() >= deadline;

            let mut path = Vec::new();
            let mut path_target = target;
            if reuse > 0
                && let Some((old, previous)) = cached.get(&id)
                && distance(*old, target) < 4.0
                && previous.len() > reuse + 1
            {
                let join = navigation::rejoin_index(previous, player, reuse);
                path = grid.route(
                    player,
                    grid.at(previous[join]),
                    &doors,
                    smooth,
                    search,
                    stop,
                );
                if path.last() == Some(&previous[join]) {
                    path.extend_from_slice(&previous[join + 1..]);
                    path_target = *old;
                } else {
                    path.clear();
                }
            }
            if path.is_empty() && active.strong_count() > 0 {
                path = grid.route(player, target, &doors, smooth, search, stop);
            }
            if active.strong_count() == 0 {
                return;
            }
            let route = Route {
                id,
                path: grid.route_positions(&path),
                color,
            };
            if chosen {
                if count > 1 && reply.send(RouteBatch::Selected(route.clone())).is_err() {
                    return;
                }
                batch.routes.push(route);
            } else {
                batch.routes.insert(0, route);
            }
            if !search.limited {
                batch.cached.insert(id, (path_target, path));
            }
        }
        let _ = reply.send(RouteBatch::Complete(batch));
    }
}

#[test]
fn a_full_queue_never_blocks_the_frame_or_replies_on_another_jobs_channel() {
    let grid = Arc::new(Grid {
        width: 80,
        height: 1,
        walkable: vec![1; 80],
        tile_heights: vec![],
        sub_heights: vec![],
    });
    let request = |id| Request {
        player: grid.at([1, 0]),
        targets: vec![Target {
            id,
            position: grid.at([id, 0]),
            color: [1, 2, 3],
            chosen: true,
        }],
        doors: HashSet::new(),
        cached: Cache::new(),
        budget: Duration::from_millis(80),
        smooth: true,
        reuse: 0,
    };
    // Control the dequeue point instead of racing a real search thread.
    let (queue, receiver) = mpsc::sync_channel(1);
    let mut worker = Worker { queue: Some(queue) };
    let first = worker.submit(&grid, request(20)).unwrap();
    let RouteJob { targets, updates } = first;
    drop(targets);
    assert!(worker.submit(&grid, request(30)).is_none());
    let cancelled = receiver.try_recv().unwrap();
    let latest = worker.submit(&grid, request(40)).unwrap();
    let mut search = RouteSearch::default();
    cancelled.run(&grid, &mut search);
    assert!(matches!(
        updates.try_recv(),
        Err(mpsc::TryRecvError::Disconnected)
    ));
    assert!(matches!(
        latest.updates.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    ));
    receiver.try_recv().unwrap().run(&grid, &mut search);
    let RouteBatch::Complete(batch) = latest.updates.try_recv().unwrap() else {
        panic!("expected full result");
    };
    assert_eq!(batch.routes[0].id, 40);
    assert_eq!(batch.routes[0].path.last().unwrap().x, 40.);
}
