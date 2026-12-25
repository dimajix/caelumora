#!/bin/sh
# Checks the rulebook against its budget (AGENTS.md, "The rulebook"): the documents read before
# every work, in tokens estimated as characters / 4. Prints each file and the sum, and fails if the
# sum exceeds the budget.
#
#   check-rules-size.sh
set -eu

budget=26210
cd "$(git rev-parse --show-toplevel)"

total=0
for file in AGENTS.md docs/CODING-GUIDELINES.md docs/PATTERNS.md docs/ARCHITECTURE.md \
    .claude/agents/reviewer.md; do
    tokens=$(( $(wc -m < "$file") / 4 ))
    total=$(( total + tokens ))
    printf '%6d  %s\n' "$tokens" "$file"
done
printf '%6d  total, budget %d\n' "$total" "$budget"
if [ "$total" -gt "$budget" ]; then
    echo "check-rules-size.sh: the rulebook exceeds its budget by $(( total - budget )) tokens" >&2
    exit 1
fi
