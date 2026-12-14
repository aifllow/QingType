use super::{
    fit::{Sample, optimize},
    student::{MAX, Row, Stats, sites},
};
use std::{io, path::Path, sync::Arc};

fn samples(line: &str) -> Option<(usize, Vec<Sample>)> {
    let mut cols = line.split('\t');
    let id = cols.next()?.parse().ok()?;
    let n = cols.next()?.parse().ok()?;
    let margin: f32 = cols.next()?.parse().ok()?;
    if !(10..=MAX).contains(&n) || !margin.is_finite() {
        return None;
    }
    let (mut pos, mut a, mut b, mut labels) = (vec![], vec![], vec![], vec![]);
    for cell in cols {
        let mut f = cell.split(',');
        let j: usize = f.next()?.parse().ok()?;
        let x: f32 = f.next()?.parse().ok()?;
        let y: f32 = f.next()?.parse().ok()?;
        let label: usize = f.next()?.parse().ok()?;
        if j >= n
            || pos.last().is_some_and(|&p| j <= p)
            || !x.is_finite()
            || !y.is_finite()
            || label > 1
            || f.next().is_some()
        {
            return None;
        }
        pos.push(j);
        a.push(x);
        b.push(y);
        labels.push(label);
    }
    if !(1..=5).contains(&pos.len()) {
        return None;
    }
    let pairs = sites(n, margin, &pos, &a, &b);
    let context: Arc<[Row]> = pairs.as_flattened().into();
    let rows = pairs
        .into_iter()
        .zip(labels)
        .map(|(pair, target)| Sample {
            answers: pair.into_iter().map(|r| vec![r]).collect(),
            context: Some(context.clone()),
            target,
            teacher: None,
        })
        .collect();
    Some((id, rows))
}

pub(super) fn train(data: &str, folder: &Path) -> io::Result<()> {
    let (mut train, mut valid) = (vec![], vec![]);
    let mut previous = None;
    for (i, line) in data.lines().enumerate() {
        let (id, rows) = samples(line)
            .filter(|(id, _)| previous.is_none_or(|p| *id > p))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("第 {} 行的位置特征或序号有误", i + 1),
                )
            })?;
        previous = Some(id);
        if id % 10 == 0 {
            valid.extend(rows)
        } else {
            train.extend(rows)
        }
    }
    std::fs::create_dir(folder)?;
    optimize(train, valid, Stats::default(), folder, 0., "select")
}

#[test]
fn ordered_sites_share_the_same_context() {
    let (_, rows) = samples("1\t12\t0.1\t2,0,4,1\t6,6,3,0").unwrap();
    assert_eq!(rows[1].context.as_ref().unwrap().len(), 4);
    assert_eq!(rows[0].target, 1);
    for cell in ["12,1,1,0", "1,NaN,1,0", "2,1,1,2", "5,1,1,0\t4,1,1,1"] {
        assert!(samples(&format!("1\t12\t0.1\t{cell}")).is_none());
    }
}
