#!/bin/sh
# Daily upstream sync for this fork.
# Exit: 0 no drift, 2 clean rebase ready, 3 broken/conflict, 1 error.
set -u
UPSTREAM_URL="${UPSTREAM_URL:-https://github.com/raphamorim/rio.git}"
UPSTREAM_BRANCH="${UPSTREAM_BRANCH:-main}"
REPORT="${1:-upstream-sync-report.md}"
export GIT_EDITOR=true GIT_SEQUENCE_EDITOR=true
# Rebase needs a committer identity; runners have none by default.
git config user.name >/dev/null 2>&1 || git config user.name "github-actions[bot]"
git config user.email >/dev/null 2>&1 || git config user.email "41898282+github-actions[bot]@users.noreply.github.com"

git remote remove upstream 2>/dev/null || true
git remote add upstream "$UPSTREAM_URL" || exit 1
git fetch --quiet upstream "$UPSTREAM_BRANCH" || exit 1
UP="upstream/$UPSTREAM_BRANCH"
HEAD_SHA=$(git rev-parse HEAD)
UP_SHA=$(git rev-parse "$UP")
MB=$(git merge-base HEAD "$UP") || exit 1
AHEAD=$(git rev-list --count "$MB..HEAD")
BEHIND=$(git rev-list --count "$MB..$UP")
{
  echo "Upstream: $UPSTREAM_URL ($UPSTREAM_BRANCH)"
  echo "Fork HEAD: $HEAD_SHA"
  echo "Upstream tip: $UP_SHA"
  echo "Merge-base: $MB"
  echo "Fork patch commits ahead: $AHEAD; upstream commits behind: $BEHIND"
  echo
  echo "Upstream range: $MB..$UP_SHA"
  git log --oneline "$MB..$UP" | head -n 50
  echo
  echo "Fork patch commits:"
  git log --oneline "$MB..HEAD"
} > "$REPORT"

if git merge-base --is-ancestor "$UP" HEAD; then
  echo "No drift: upstream tip already in fork." >> "$REPORT"
  exit 0
fi
MERGES=$(git log --merges --oneline "$MB..HEAD")
if [ -n "$MERGES" ]; then
  { echo; echo "Broken: merge commits in fork patch stack, cannot safely rebase:"; echo "$MERGES"; } >> "$REPORT"
  exit 3
fi
if git rebase "$UP" >>"$REPORT" 2>&1; then
  { echo; echo "Clean rebase onto $UP_SHA. New HEAD: $(git rev-parse HEAD)"; } >> "$REPORT"
  exit 2
fi
{
  echo
  echo "Broken: rebase conflict. Conflicted files:"
  git diff --name-only --diff-filter=U
} >> "$REPORT"
git rebase --abort 2>/dev/null || true
exit 3
