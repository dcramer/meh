use std::{
    future::{Future, poll_fn},
    pin::Pin,
    task::Poll,
};

enum Its<F: Future> {
    Going(Pin<Box<F>>),
    Done(F::Output),
}

pub async fn together<F: Future>(all: impl Iterator<Item = F>) -> Vec<F::Output> {
    let mut all: Vec<_> = all.map(|it| Its::Going(Box::pin(it))).collect();
    poll_fn(|cx| {
        let mut is_done = true;
        for it in &mut all {
            if let Its::Going(going) = it {
                match going.as_mut().poll(cx) {
                    Poll::Ready(output) => *it = Its::Done(output),
                    Poll::Pending => is_done = false,
                }
            }
        }
        if is_done {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    })
    .await;
    let done = all.into_iter().filter_map(|it| match it {
        Its::Done(output) => Some(output),
        Its::Going(_) => None,
    });
    done.collect()
}
