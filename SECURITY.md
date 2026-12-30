# Security policy

## Reporting a vulnerability

Report vulnerabilities in the Safelock program through GitHub private vulnerability reporting for this repository:

1. Open the **Security** tab of https://github.com/SafelockHQ/safelock-program.
2. Select **Report a vulnerability**.
3. Fill in the form and submit it. The report is visible only to you and the repository maintainers.

Do not open a public issue, pull request or discussion for a vulnerability, and do not post details on X or Telegram before a fix is deployed.

## What to include

- The instruction and accounts involved.
- The steps or a test that reproduces the problem.
- The effect, for example which tokens or records are affected.
- The cluster, and the transaction signature if there is one.

Test against a local validator or devnet. Do not test against locks or tokens that belong to other people.

Never include a private key or seed phrase in a report.

## Scope

In scope:

- The program source in this repository.
- The program deployed on Solana mainnet at `6LyQf23cWjMtoAA9ach4mueVdzQcADhatim4DnRq2XQ2`.

Out of scope:

- The SPL Token and Token-2022 programs, Anchor and the Solana runtime. Report those to their own projects.
- The powers described under "Upgrade authority and admin" in the README.
- Wallets, RPC providers and other third-party services.
