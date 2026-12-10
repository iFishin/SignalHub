use crate::notify::Notifier;
use crate::state::Store;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// 有会话要看时的检查间隔。TTL 精度够用。
const TICK_BUSY: Duration = Duration::from_millis(250);

/// 一条会话都没有时的间隔。
///
/// **只按「有没有会话」降频**（判据是 `Store::is_idle`），不按「最近有没有变化」：
/// 后者会把「有会话、但安静待着」也拖进慢档，而那时候 TTL 正在倒计时 —— `done`
/// 只活 180 秒，慢一拍就是过期晚一拍，细环的进度也会跳档。会话表空了才是真的
/// 没事可做：没有要过期的东西，也没有 pid 要探（`refresh_liveness` 那趟唯一的
/// 开销就是逐个 `kill(pid, 0)`）。
///
/// 空闲时**上报不会因此变慢**：`mutate` 自己推快照，不经过巡检；下一拍看到有会话
/// 就自动回到 250ms。所以这里放宽只影响「醒着的次数」，不影响灯跟手的程度。
const TICK_IDLE: Duration = Duration::from_millis(1500);

/// 这一拍照完之后，下一拍该等多久。
fn next_interval(idle: bool) -> Duration {
    if idle { TICK_IDLE } else { TICK_BUSY }
}

/// 定期丢弃过期会话并重算聚合。
/// 没有这个任务，TTL 就只是写在数据里、没人执行的规则。
pub fn spawn(notify: Notifier, store: Arc<Mutex<Store>>) {
    tauri::async_runtime::spawn(async move {
        // **第一拍立刻跑**（`wait` 从 0 开始）：启动时先对一次账，别让第一帧等
        // 1.5 秒。之后每拍自己决定下一拍等多久 —— 用 `sleep` 而不是 `interval`，
        // 因为周期是这拍结束才知道的（`interval` 的周期建好就定了）。
        let mut wait = Duration::ZERO;
        loop {
            if !wait.is_zero() {
                tokio::time::sleep(wait).await;
            }
            // **只在真的变了之后才建快照，而且仍在同一把锁里。**
            //
            // 快照要给每个组克隆名字和消息、还要排两次序；而空闲时这个循环每秒跑
            // 四次，每次都白建一份没人要的 —— 灯球是常驻的，那点开销会一直跑下去。
            //
            // **不能写成「先解锁、变了再重新加锁」**：两次加锁之间别的线程可以改
            // store，那样推出去的快照和「什么东西变了」这个判断就对不上了。
            let (snapshot, idle) = {
                let mut guard = store.lock().expect("state store poisoned");
                let now = std::time::Instant::now();
                // **先探活、再过期。** 顺序反了的话，进程刚死的会话会先被 expire
                // 转成 stale（或跳进宽限期），探活那一趟就看不见它已经没了。
                let mut changed = guard.refresh_liveness(now, &|pid| crate::proc::alive(pid));
                changed |= guard.expire(now);
                // `idle` 在这一拍结束时取：`expire` 可能刚把最后一条会话删掉，
                // 那这一拍就该慢下来了，不用再等一轮。
                (if changed { Some(guard.snapshot()) } else { None }, guard.is_idle())
            };
            wait = next_interval(idle);
            if let Some(snapshot) = snapshot {
                notify(&snapshot);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{next_interval, TICK_BUSY, TICK_IDLE};
    use std::time::Duration;

    /// 空闲才放慢，有会话必须留在快档 —— 反过来的话「跑完了」那一格 TTL 会
    /// 晚到，而灯正是靠它把状态翻成 `stale`。
    #[test]
    fn only_an_empty_store_slows_the_sweep_down() {
        assert_eq!(next_interval(true), TICK_IDLE);
        assert_eq!(next_interval(false), TICK_BUSY);
        assert!(
            TICK_IDLE > TICK_BUSY,
            "慢档必须真的比快档慢，否则这次降频没有任何效果"
        );
        // 上限也给钉住：空闲档一旦被写成秒级以上，「刚完成」那 180 秒的
        // TTL 就会在灯上明显延后 —— 那是这条降频最容易被后人改坏的地方。
        assert_eq!(TICK_BUSY, Duration::from_millis(250));
        assert!(TICK_IDLE <= Duration::from_millis(2000));
    }
}
