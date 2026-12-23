set -uo pipefail
f=crates/ardia-app/src/plugins/v3/event_journal/disk_queue.rs
cp "$f" /tmp/disk_queue.orig
echo "== fix"
cargo test -p ardia-app --lib plugins::v3::event_journal 2>&1 | grep -E "^test |test result|panicked" ; j=${PIPESTATUS[0]}; echo "journal_exit=$j"
cargo test -p ardia-app --lib counted::guard 2>&1 | grep -E "test result" ; g=${PIPESTATUS[0]}; echo "guard_exit=$g"
mutate() {
  name=$1; expr=$2; filter=$3
  cp /tmp/disk_queue.orig "$f"
  sed -i.bak "$expr" "$f" && rm -f "$f.bak"
  if cmp -s "$f" /tmp/disk_queue.orig; then echo "MUTATION_NOT_APPLIED $name"; echo "0" > /tmp/m_$name; return; fi
  echo "== mutation: $name"
  cargo test -p ardia-app --lib "$filter" 2>&1 | grep -E "^test |test result|panicked|bytes queued|data lost|runs early|\[\"" | head -12; r=${PIPESTATUS[0]}
  echo "${name}_exit=$r"; echo "$r" > /tmp/m_$name
}
mutate coalescing_off_stall 's/if let DiskOp::Rewrite { for_purge, .. } = &mut op {/if let (true, DiskOp::Rewrite { for_purge, .. }) = (false, \&mut op) {/' plugins::v3::event_journal::tests::a_stalled_writer_keeps_the_queue_bounded_and_loses_nothing
mutate coalescing_off_exhaustive 's/if let DiskOp::Rewrite { for_purge, .. } = &mut op {/if let (true, DiskOp::Rewrite { for_purge, .. }) = (false, \&mut op) {/' every_short_push_order
mutate push_back 's/self.ops.insert(at, op);/self.ops.push_back(op);/' every_short_push_order
mutate purge_flag_dropped '/\*for_purge |= \*purges;/d' every_short_push_order
mutate append_ahead 's/self.ops.insert(at, op);/self.ops.insert(if matches!(op, DiskOp::Append { .. }) { 0 } else { at }, op);/' every_short_push_order
cp /tmp/disk_queue.orig "$f"
ok=1; [ "$j" = 0 ] && [ "$g" = 0 ] || ok=0
for m in coalescing_off_stall coalescing_off_exhaustive push_back purge_flag_dropped append_ahead; do [ "$(cat /tmp/m_$m)" != 0 ] || ok=0; done
echo "all_ok=$ok"; [ $ok = 1 ]
