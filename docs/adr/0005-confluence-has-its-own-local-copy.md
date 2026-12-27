# Confluence has its own local copy

Pages are stored in an encrypted file of their own next to the one of Jira, with the same key, and a thread of its own keeps it up to date. Texts of pages are many times larger than work items, and Confluence has no changes in common with Jira.

## Considered Options

- **Tables in Jira's file**: one file and one transaction. But the first copy of 20,000 pages would hold the write lock while someone moves cards, and a change to one layout would touch the other.
- **Only pages you opened**: a small file. But then the tree, search and lists of pages wait for the network, which is what Jirst exists to avoid.

## Consequences

- An edit that touches both, such as making a work item from a page, is two pending edits.
- Both threads share one `Client`, so that a 429 makes both wait.
- Signing out deletes both files. A test looks for anything that stays behind.
- Reading over both, as the palette does, asks two stores and merges the answers.
