> Portfolio copy of Safelock, built by ZeroBuild Lab. The project's own repository: https://github.com/SafelockHQ/safelock-program - website: https://safelock.finance

# Safelock program

Safelock is a Solana program that locks or burns tokens and writes a numbered record of each lock or burn on-chain.

- **Lock:** tokens move from the owner's token account into a vault controlled by the program until a date the owner sets.
- **Burn:** the token program destroys the tokens, and the record stays.

It works with SPL Token mints, and with Token-2022 mints whose extensions are on the [allowed list](#token-2022-extension-policy). It is written in Rust with Anchor 1.2.2.

## Addresses

| | Solana mainnet |
|---|---|
| Program | `6LyQf23cWjMtoAA9ach4mueVdzQcADhatim4DnRq2XQ2` |
| Config PDA | `B6PLA8X8gKJ1zFCrhg7uhA8cKTKC6sY8jogxFUWu8ry1` |

Links: [safelock.finance](https://safelock.finance) · X [@SafelockHQ](https://x.com/SafelockHQ) · Telegram alerts [t.me/safelock_alert](https://t.me/safelock_alert)

## Repository layout

```
Cargo.toml    package manifest and release profile
Cargo.lock    pinned dependency versions
src/lib.rs    the whole program, including its unit tests
```

## Instructions

Accounts are listed in the order the program expects. `s` means signer, `w` means writable.

### `initialize(fee_lamports: u64)`

Creates the config account. It can succeed only once, because the config PDA can be created only once. The signer becomes the admin.

| # | Account | | Notes |
|---|---|---|---|
| 1 | `config` | w | PDA `["config"]`, created here |
| 2 | `admin` | s, w | pays the rent |
| 3 | `fee_recipient` | | any address |
| 4 | `system_program` | | |

### `set_fee(fee_lamports: u64)` and `set_fee_recipient(new_recipient: Pubkey)`

Admin only. Each one writes a single field of the config.

| # | Account | | Notes |
|---|---|---|---|
| 1 | `config` | w | PDA `["config"]` |
| 2 | `admin` | s | must equal `config.admin` |

### `create_lock(amount: u64, unlock_ts: i64, label: String)`

Charges the fee, creates the record and the vault, and moves `amount` into the vault. `amount` is in base units, `unlock_ts` is a Unix time in the future, and `label` is at most 32 bytes. The instruction fails if the vault does not hold exactly `amount` after the transfer.

| # | Account | | Notes |
|---|---|---|---|
| 1 | `config` | w | PDA `["config"]` |
| 2 | `lock` | w | PDA `["lock", config.lock_count as u64 LE]`, created here |
| 3 | `mint` | | |
| 4 | `vault` | w | PDA `["vault", lock]`, created here, token authority is `lock` |
| 5 | `owner_ata` | w | token account of `owner` for `mint` |
| 6 | `fee_recipient` | w | must equal `config.fee_recipient` |
| 7 | `owner` | s, w | pays the fee and the rent |
| 8 | `token_program` | | SPL Token or Token-2022, whichever owns the mint |
| 9 | `system_program` | | |
| 10 | `rent` | | rent sysvar |

### `create_burn(amount: u64, label: String)`

Charges the fee, burns `amount` from the owner's token account and creates a record with status burned. The record has no vault and its `unlock_ts` is 0.

| # | Account | | Notes |
|---|---|---|---|
| 1 | `config` | w | PDA `["config"]` |
| 2 | `lock` | w | PDA `["lock", config.lock_count as u64 LE]`, created here |
| 3 | `mint` | w | |
| 4 | `owner_ata` | w | token account of `owner` for `mint` |
| 5 | `fee_recipient` | w | must equal `config.fee_recipient` |
| 6 | `owner` | s, w | pays the fee and the rent |
| 7 | `token_program` | | |
| 8 | `system_program` | | |

### `unlock()`

Owner only, from `unlock_ts` onwards. Transfers the recorded amount to the owner's token account, closes the vault and sets the status to withdrawn. No fee.

| # | Account | | Notes |
|---|---|---|---|
| 1 | `lock` | w | PDA `["lock", id as u64 LE]`; its `owner`, `mint` and `vault` must match |
| 2 | `mint` | | |
| 3 | `vault` | w | |
| 4 | `owner_ata` | w | token account of `owner` for `mint` |
| 5 | `owner` | s, w | receives the vault rent |
| 6 | `token_program` | | |

### `burn_locked()`

Owner only, at any time while the record is still locked, before or after `unlock_ts`. Burns the recorded amount from the vault, closes the vault and sets the status to burned. No fee.

| # | Account | | Notes |
|---|---|---|---|
| 1 | `lock` | w | PDA `["lock", id as u64 LE]`; its `owner`, `mint` and `vault` must match |
| 2 | `mint` | w | |
| 3 | `vault` | w | |
| 4 | `owner` | s, w | receives the vault rent |
| 5 | `token_program` | | |

There is no instruction to move the unlock date, change the owner of a record or delete a record.

## State

Both accounts start with the 8-byte Anchor discriminator. Integers are little-endian.

**Config** (88 bytes): `admin: Pubkey`, `fee_recipient: Pubkey`, `fee_lamports: u64`, `lock_count: u64`.

**Lock** (173 bytes allocated): `id: u64`, `owner: Pubkey`, `mint: Pubkey`, `vault: Pubkey`, `amount: u64`, `created_at: i64`, `unlock_ts: i64`, `status: u8`, `label: String`. Status is 0 locked, 1 withdrawn or 2 burned. Ids start at 0.

## Upgrade authority and admin

- **The program is upgradeable.** The upgrade authority is a single wallet. An upgrade can change any rule described here, including the rules for existing locks. `solana program show 6LyQf23cWjMtoAA9ach4mueVdzQcADhatim4DnRq2XQ2 --url mainnet-beta` prints the current authority.
- **The admin can change only the fee and the fee recipient.** The admin instructions take no lock, vault or mint account. No instruction changes the admin.
- **Fee:** a flat amount in lamports per `create_lock` or `create_burn`, read from the config. It is 0.2 SOL on mainnet at the time of writing. The program rejects any fee above 0.5 SOL (`MAX_FEE_LAMPORTS`).
- **Fee changes do not affect existing locks.** The fee is charged once, at creation. `unlock` and `burn_locked` do not read the config.

## Token-2022 extension policy

`create_lock` and `create_burn` check the mint before any tokens move. SPL Token mints have no extensions and pass. A Token-2022 mint passes only if every extension on it is allowed; anything else is rejected.

**Allowed**

| Extension | Reason |
|---|---|
| MetadataPointer, TokenMetadata | data only |
| GroupPointer, TokenGroup, GroupMemberPointer, TokenGroupMember | data only |
| MintCloseAuthority | a mint can be closed only when its supply is zero |
| InterestBearingConfig, ScaledUiAmount | change the displayed amount, not the base units |
| DefaultAccountState, when new accounts start initialized | the vault starts usable |

**Rejected**

| Extension or condition | Error |
|---|---|
| Mint owned by neither token program | 6007 `UnsupportedTokenProgram` |
| Malformed mint data | 6008 `MalformedMint` |
| TransferFeeConfig | 6009 `MintTransferFee` |
| ConfidentialTransferMint | 6010 `MintConfidentialTransfer` |
| DefaultAccountState, when new accounts start frozen | 6011 `MintDefaultAccountStateFrozen` |
| NonTransferable | 6012 `MintNonTransferable` |
| PermanentDelegate | 6013 `MintPermanentDelegate` |
| TransferHook | 6014 `MintTransferHook` |
| ConfidentialTransferFeeConfig | 6015 `MintConfidentialTransferFee` |
| ConfidentialMintBurn | 6016 `MintConfidentialMintBurn` |
| Pausable | 6017 `MintPausable` |
| PermissionedBurn | 6018 `MintPermissionedBurn` |
| Account-only extension on a mint, or any unknown type | 6019 `MintUnknownExtension` |

The policy does not check the freeze authority. If a mint has one, its holder can freeze a vault, and `unlock` and `burn_locked` then fail until the vault is thawed.

### Other errors

| Code | Name | Meaning |
|---|---|---|
| 6000 | `ZeroAmount` | amount is zero |
| 6001 | `LabelTooLong` | label is longer than 32 bytes |
| 6002 | `UnlockInPast` | unlock time is not in the future |
| 6003 | `StillLocked` | `unlock` was called before `unlock_ts` |
| 6004 | `AlreadySettled` | the record is already withdrawn or burned |
| 6005 | `FeeTooHigh` | fee is above the program maximum |
| 6006 | `Overflow` | record counter overflow |
| 6020 | `AmountMismatch` | the vault did not receive the exact amount |

## Build and test

Requirements: Rust (through rustup) and the Solana CLI, which provides `cargo build-sbf`.

```sh
cargo test
cargo build-sbf -- --locked
```

`cargo test` runs the unit tests for the Token-2022 mint policy. They need no validator and no network access to a cluster. The build writes `target/deploy/safelock.so`.

The repository does not include an IDL file.

## Compare the deployed bytecode

Download the program from mainnet and hash it:

```sh
solana program dump 6LyQf23cWjMtoAA9ach4mueVdzQcADhatim4DnRq2XQ2 deployed.so --url mainnet-beta
head -c 226544 deployed.so | sha256sum
```

Expected result:

```
b7259e45f9b80b4814d3c2c12f139b4fbc7640ff948d7df0f673a274054a1e64
```

The program account is larger than the program. The compiled file is 226,544 bytes and the rest of the account is zero padding, so only the first 226,544 bytes are hashed.

Then hash your own build:

```sh
sha256sum target/deploy/safelock.so
```

The two hashes match only if the source, the dependency versions and the compiler toolchain are all the same. The toolchain version of the deployed build is not recorded here, so a different hash from your own build does not by itself mean that the source differs. If the mainnet hash differs from the value above, the program has been upgraded since this file was written.

## Reporting a vulnerability

See [SECURITY.md](SECURITY.md).
