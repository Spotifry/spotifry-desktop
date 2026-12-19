// Adapted from Mochy Desktop (https://github.com/ryukeicii/Mochy-Desktop), GPL-3.0.
// orders a frame's passes so offscreen work runs first and draws into the same target share one gpu pass

// a planned pass as the scheduler sees it, where it draws, whether it starts by clearing and what it reads
pub(crate) struct PassInfo<T> {
    pub target: T,
    pub clears: bool,
    pub reads: Vec<T>,
}

// groups of pass indices in the order to run them, each group becoming one gpu render pass
pub(crate) fn schedule<T: Copy + PartialEq>(passes: &[PassInfo<T>], is_main: impl Fn(T) -> bool) -> Vec<Vec<usize>> {
    let n = passes.len();
    // a pass waits for every earlier pass that touches what it draws into, or draws into what it reads
    let mut waits = vec![0usize; n];
    let mut unblocks: Vec<Vec<usize>> = vec![Vec::new(); n];
    for j in 0..n {
        for i in 0..j {
            let (a, b) = (&passes[i], &passes[j]);
            if a.target == b.target || b.reads.contains(&a.target) || a.reads.contains(&b.target) {
                waits[j] += 1;
                unblocks[i].push(j);
            }
        }
    }

    let mut ready: Vec<usize> = (0..n).filter(|&j| waits[j] == 0).collect();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    while !ready.is_empty() {
        let open = groups.last().map(|g| passes[g[0]].target);
        let joins = |j: usize| Some(passes[j].target) == open && !passes[j].clears;
        // keep drawing into the open target if its next pass is ready, otherwise get offscreen work out of the way, then the frame
        let pick = ready
            .iter()
            .position(|&j| joins(j))
            .or_else(|| ready.iter().position(|&j| !is_main(passes[j].target)))
            .unwrap_or(0);
        let j = ready.remove(pick);
        match groups.last_mut() {
            Some(group) if joins(j) => group.push(j),
            _ => groups.push(vec![j]),
        }
        for &k in &unblocks[j] {
            waits[k] -= 1;
            if waits[k] == 0 {
                let at = ready.partition_point(|&r| r < k);
                ready.insert(at, k);
            }
        }
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: u32 = 0;

    fn pass(target: u32, clears: bool, reads: &[u32]) -> PassInfo<u32> {
        PassInfo {
            target,
            clears,
            reads: reads.to_vec(),
        }
    }

    #[test]
    fn layers_run_first_so_the_frame_draws_in_one_pass() {
        // frame, layer 1 drawn and blurred into 2, composited, then layer 3 the same way
        let passes = [
            pass(ROOT, true, &[]),
            pass(1, true, &[]),
            pass(2, true, &[1]),
            pass(ROOT, false, &[2]),
            pass(3, true, &[]),
            pass(4, true, &[3]),
            pass(ROOT, false, &[4]),
        ];
        let groups = schedule(&passes, |t| t == ROOT);
        assert_eq!(groups.last().unwrap(), &vec![0, 3, 6]);
        assert_eq!(groups.iter().filter(|g| passes[g[0]].target == ROOT).count(), 1);
    }

    #[test]
    fn glass_still_reads_the_frame_drawn_so_far() {
        // frame, backdrop reads the frame into 1, composited back, more frame drawing
        let passes = [
            pass(ROOT, true, &[]),
            pass(1, true, &[ROOT]),
            pass(ROOT, false, &[1]),
            pass(ROOT, false, &[]),
        ];
        let groups = schedule(&passes, |t| t == ROOT);
        assert_eq!(groups, vec![vec![0], vec![1], vec![2, 3]]);
    }

    #[test]
    fn a_reused_texture_waits_for_its_last_reader() {
        // texture 1 is read by the frame, then cleared and drawn again for something else
        let passes = [
            pass(ROOT, true, &[]),
            pass(1, true, &[]),
            pass(ROOT, false, &[1]),
            pass(1, true, &[]),
            pass(ROOT, false, &[1]),
        ];
        let order: Vec<usize> = schedule(&passes, |t| t == ROOT).concat();
        let at = |i: usize| order.iter().position(|&p| p == i).unwrap();
        assert!(at(2) < at(3));
        assert!(at(3) < at(4));
    }
}
