use anchor_lang::prelude::*;
use anchor_lang::system_program;
use anchor_spl::token_interface::{
    self as token, BurnChecked, CloseAccount, Mint, TokenAccount, TokenInterface, TransferChecked,
};

declare_id!("6LyQf23cWjMtoAA9ach4mueVdzQcADhatim4DnRq2XQ2");

const STATUS_LOCKED: u8 = 0;
const STATUS_WITHDRAWN: u8 = 1;
const STATUS_BURNED: u8 = 2;
const MAX_LABEL: usize = 32;
const MAX_FEE_LAMPORTS: u64 = 500_000_000; // hard cap 0.5 SOL

#[program]
pub mod safelock {
    use super::*;

    pub fn initialize(ctx: Context<Initialize>, fee_lamports: u64) -> Result<()> {
        require!(fee_lamports <= MAX_FEE_LAMPORTS, SafelockError::FeeTooHigh);
        let c = &mut ctx.accounts.config;
        c.admin = ctx.accounts.admin.key();
        c.fee_recipient = ctx.accounts.fee_recipient.key();
        c.fee_lamports = fee_lamports;
        c.lock_count = 0;
        Ok(())
    }

    pub fn set_fee(ctx: Context<AdminOnly>, fee_lamports: u64) -> Result<()> {
        require!(fee_lamports <= MAX_FEE_LAMPORTS, SafelockError::FeeTooHigh);
        ctx.accounts.config.fee_lamports = fee_lamports;
        Ok(())
    }

    pub fn set_fee_recipient(ctx: Context<AdminOnly>, new_recipient: Pubkey) -> Result<()> {
        ctx.accounts.config.fee_recipient = new_recipient;
        Ok(())
    }

    // Lock tokens into a vault owned by the lock PDA until unlock_ts.
    pub fn create_lock(
        ctx: Context<CreateLock>,
        amount: u64,
        unlock_ts: i64,
        label: String,
    ) -> Result<()> {
        require!(amount > 0, SafelockError::ZeroAmount);
        require!(label.len() <= MAX_LABEL, SafelockError::LabelTooLong);
        let now = Clock::get()?.unix_timestamp;
        require!(unlock_ts > now, SafelockError::UnlockInPast);
        mint_policy::check_mint(&ctx.accounts.mint.to_account_info())?;

        let (id, fee) = {
            let c = &mut ctx.accounts.config;
            let id = c.lock_count;
            c.lock_count = id.checked_add(1).ok_or(SafelockError::Overflow)?;
            (id, c.fee_lamports)
        };

        pay_fee(
            fee,
            &ctx.accounts.owner,
            &ctx.accounts.fee_recipient,
            &ctx.accounts.system_program,
        )?;

        token::transfer_checked(
            CpiContext::new(
                ctx.accounts.token_program.key(),
                TransferChecked {
                    from: ctx.accounts.owner_ata.to_account_info(),
                    mint: ctx.accounts.mint.to_account_info(),
                    to: ctx.accounts.vault.to_account_info(),
                    authority: ctx.accounts.owner.to_account_info(),
                },
            ),
            amount,
            ctx.accounts.mint.decimals,
        )?;
        // The vault is new: it must now hold exactly `amount`, so the record never claims more than was received.
        ctx.accounts.vault.reload()?;
        require!(ctx.accounts.vault.amount == amount, SafelockError::AmountMismatch);

        let l = &mut ctx.accounts.lock;
        l.id = id;
        l.owner = ctx.accounts.owner.key();
        l.mint = ctx.accounts.mint.key();
        l.vault = ctx.accounts.vault.key();
        l.amount = amount;
        l.created_at = now;
        l.unlock_ts = unlock_ts;
        l.status = STATUS_LOCKED;
        l.label = label;
        Ok(())
    }

    // Burn directly from the wallet in one transaction and keep a record for the proof page.
    pub fn create_burn(ctx: Context<CreateBurn>, amount: u64, label: String) -> Result<()> {
        require!(amount > 0, SafelockError::ZeroAmount);
        require!(label.len() <= MAX_LABEL, SafelockError::LabelTooLong);
        let now = Clock::get()?.unix_timestamp;
        mint_policy::check_mint(&ctx.accounts.mint.to_account_info())?;

        let (id, fee) = {
            let c = &mut ctx.accounts.config;
            let id = c.lock_count;
            c.lock_count = id.checked_add(1).ok_or(SafelockError::Overflow)?;
            (id, c.fee_lamports)
        };

        pay_fee(
            fee,
            &ctx.accounts.owner,
            &ctx.accounts.fee_recipient,
            &ctx.accounts.system_program,
        )?;

        token::burn_checked(
            CpiContext::new(
                ctx.accounts.token_program.key(),
                BurnChecked {
                    mint: ctx.accounts.mint.to_account_info(),
                    from: ctx.accounts.owner_ata.to_account_info(),
                    authority: ctx.accounts.owner.to_account_info(),
                },
            ),
            amount,
            ctx.accounts.mint.decimals,
        )?;

        let l = &mut ctx.accounts.lock;
        l.id = id;
        l.owner = ctx.accounts.owner.key();
        l.mint = ctx.accounts.mint.key();
        l.vault = Pubkey::default();
        l.amount = amount;
        l.created_at = now;
        l.unlock_ts = 0;
        l.status = STATUS_BURNED;
        l.label = label;
        Ok(())
    }

    // Withdraw after unlock_ts.
    pub fn unlock(ctx: Context<Unlock>) -> Result<()> {
        let now = Clock::get()?.unix_timestamp;
        require!(ctx.accounts.lock.status == STATUS_LOCKED, SafelockError::AlreadySettled);
        require!(now >= ctx.accounts.lock.unlock_ts, SafelockError::StillLocked);

        let amount = ctx.accounts.lock.amount;
        let id_bytes = ctx.accounts.lock.id.to_le_bytes();
        let (_, bump) =
            Pubkey::find_program_address(&[b"lock".as_ref(), id_bytes.as_ref()], ctx.program_id);
        let bump_arr = [bump];
        let seeds: &[&[u8]] = &[b"lock".as_ref(), id_bytes.as_ref(), bump_arr.as_ref()];
        let signer: &[&[&[u8]]] = &[seeds];

        token::transfer_checked(
            CpiContext::new_with_signer(
                ctx.accounts.token_program.key(),
                TransferChecked {
                    from: ctx.accounts.vault.to_account_info(),
                    mint: ctx.accounts.mint.to_account_info(),
                    to: ctx.accounts.owner_ata.to_account_info(),
                    authority: ctx.accounts.lock.to_account_info(),
                },
                signer,
            ),
            amount,
            ctx.accounts.mint.decimals,
        )?;
        token::close_account(CpiContext::new_with_signer(
            ctx.accounts.token_program.key(),
            CloseAccount {
                account: ctx.accounts.vault.to_account_info(),
                destination: ctx.accounts.owner.to_account_info(),
                authority: ctx.accounts.lock.to_account_info(),
            },
            signer,
        ))?;

        ctx.accounts.lock.status = STATUS_WITHDRAWN;
        Ok(())
    }

    // Burn tokens that are currently locked (any time before the lock is settled).
    pub fn burn_locked(ctx: Context<BurnLocked>) -> Result<()> {
        require!(ctx.accounts.lock.status == STATUS_LOCKED, SafelockError::AlreadySettled);

        let amount = ctx.accounts.lock.amount;
        let id_bytes = ctx.accounts.lock.id.to_le_bytes();
        let (_, bump) =
            Pubkey::find_program_address(&[b"lock".as_ref(), id_bytes.as_ref()], ctx.program_id);
        let bump_arr = [bump];
        let seeds: &[&[u8]] = &[b"lock".as_ref(), id_bytes.as_ref(), bump_arr.as_ref()];
        let signer: &[&[&[u8]]] = &[seeds];

        token::burn_checked(
            CpiContext::new_with_signer(
                ctx.accounts.token_program.key(),
                BurnChecked {
                    mint: ctx.accounts.mint.to_account_info(),
                    from: ctx.accounts.vault.to_account_info(),
                    authority: ctx.accounts.lock.to_account_info(),
                },
                signer,
            ),
            amount,
            ctx.accounts.mint.decimals,
        )?;
        token::close_account(CpiContext::new_with_signer(
            ctx.accounts.token_program.key(),
            CloseAccount {
                account: ctx.accounts.vault.to_account_info(),
                destination: ctx.accounts.owner.to_account_info(),
                authority: ctx.accounts.lock.to_account_info(),
            },
            signer,
        ))?;

        ctx.accounts.lock.status = STATUS_BURNED;
        Ok(())
    }
}

fn pay_fee<'info>(
    fee: u64,
    from: &Signer<'info>,
    to: &SystemAccount<'info>,
    sp: &Program<'info, System>,
) -> Result<()> {
    if fee == 0 {
        return Ok(());
    }
    system_program::transfer(
        CpiContext::new(
            sp.key(),
            system_program::Transfer {
                from: from.to_account_info(),
                to: to.to_account_info(),
            },
        ),
        fee,
    )
}

// ---------- accounts ----------

#[derive(Accounts)]
pub struct Initialize<'info> {
    #[account(init, payer = admin, space = 8 + Config::SPACE, seeds = [b"config"], bump)]
    pub config: Account<'info, Config>,
    #[account(mut)]
    pub admin: Signer<'info>,
    /// CHECK: any wallet that receives the fees
    pub fee_recipient: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct AdminOnly<'info> {
    #[account(mut, seeds = [b"config"], bump, has_one = admin)]
    pub config: Account<'info, Config>,
    pub admin: Signer<'info>,
}

#[derive(Accounts)]
pub struct CreateLock<'info> {
    #[account(mut, seeds = [b"config"], bump)]
    pub config: Account<'info, Config>,
    #[account(
        init, payer = owner, space = 8 + Lock::SPACE,
        seeds = [b"lock", config.lock_count.to_le_bytes().as_ref()], bump
    )]
    pub lock: Account<'info, Lock>,
    #[account(mint::token_program = token_program)]
    pub mint: InterfaceAccount<'info, Mint>,
    #[account(
        init, payer = owner,
        seeds = [b"vault", lock.key().as_ref()], bump,
        token::mint = mint, token::authority = lock, token::token_program = token_program
    )]
    pub vault: InterfaceAccount<'info, TokenAccount>,
    #[account(mut, token::mint = mint, token::authority = owner, token::token_program = token_program)]
    pub owner_ata: InterfaceAccount<'info, TokenAccount>,
    #[account(mut, address = config.fee_recipient)]
    pub fee_recipient: SystemAccount<'info>,
    #[account(mut)]
    pub owner: Signer<'info>,
    pub token_program: Interface<'info, TokenInterface>,
    pub system_program: Program<'info, System>,
    pub rent: Sysvar<'info, Rent>,
}

#[derive(Accounts)]
pub struct CreateBurn<'info> {
    #[account(mut, seeds = [b"config"], bump)]
    pub config: Account<'info, Config>,
    #[account(
        init, payer = owner, space = 8 + Lock::SPACE,
        seeds = [b"lock", config.lock_count.to_le_bytes().as_ref()], bump
    )]
    pub lock: Account<'info, Lock>,
    #[account(mut, mint::token_program = token_program)]
    pub mint: InterfaceAccount<'info, Mint>,
    #[account(mut, token::mint = mint, token::authority = owner, token::token_program = token_program)]
    pub owner_ata: InterfaceAccount<'info, TokenAccount>,
    #[account(mut, address = config.fee_recipient)]
    pub fee_recipient: SystemAccount<'info>,
    #[account(mut)]
    pub owner: Signer<'info>,
    pub token_program: Interface<'info, TokenInterface>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct Unlock<'info> {
    #[account(
        mut, seeds = [b"lock", lock.id.to_le_bytes().as_ref()], bump,
        has_one = owner, has_one = mint, has_one = vault
    )]
    pub lock: Account<'info, Lock>,
    #[account(mint::token_program = token_program)]
    pub mint: InterfaceAccount<'info, Mint>,
    #[account(mut)]
    pub vault: InterfaceAccount<'info, TokenAccount>,
    #[account(mut, token::mint = mint, token::authority = owner, token::token_program = token_program)]
    pub owner_ata: InterfaceAccount<'info, TokenAccount>,
    #[account(mut)]
    pub owner: Signer<'info>,
    pub token_program: Interface<'info, TokenInterface>,
}

#[derive(Accounts)]
pub struct BurnLocked<'info> {
    #[account(
        mut, seeds = [b"lock", lock.id.to_le_bytes().as_ref()], bump,
        has_one = owner, has_one = mint, has_one = vault
    )]
    pub lock: Account<'info, Lock>,
    #[account(mut, mint::token_program = token_program)]
    pub mint: InterfaceAccount<'info, Mint>,
    #[account(mut)]
    pub vault: InterfaceAccount<'info, TokenAccount>,
    #[account(mut)]
    pub owner: Signer<'info>,
    pub token_program: Interface<'info, TokenInterface>,
}

// ---------- state ----------

#[account]
pub struct Config {
    pub admin: Pubkey,
    pub fee_recipient: Pubkey,
    pub fee_lamports: u64,
    pub lock_count: u64,
}
impl Config {
    pub const SPACE: usize = 32 + 32 + 8 + 8;
}

#[account]
pub struct Lock {
    pub id: u64,
    pub owner: Pubkey,
    pub mint: Pubkey,
    pub vault: Pubkey,
    pub amount: u64,
    pub created_at: i64,
    pub unlock_ts: i64,
    pub status: u8, // 0 locked, 1 withdrawn, 2 burned
    pub label: String,
}
impl Lock {
    pub const SPACE: usize = 8 + 32 + 32 + 32 + 8 + 8 + 8 + 1 + 4 + MAX_LABEL;
}

#[error_code]
pub enum SafelockError {
    #[msg("Amount must be greater than zero")]
    ZeroAmount,
    #[msg("Label is too long")]
    LabelTooLong,
    #[msg("Unlock time must be in the future")]
    UnlockInPast,
    #[msg("Tokens are still locked")]
    StillLocked,
    #[msg("Lock is already settled")]
    AlreadySettled,
    #[msg("Fee is above the allowed maximum")]
    FeeTooHigh,
    #[msg("Math overflow")]
    Overflow,
    // ---- Token-2022 (appended; 6000-6006 above keep their numbers) ----
    #[msg("Mint is not owned by the SPL Token or Token-2022 program")]
    UnsupportedTokenProgram, // 6007
    #[msg("Mint account data is not a valid Token-2022 mint")]
    MalformedMint, // 6008
    #[msg("Token-2022 transfer fee mints are not supported")]
    MintTransferFee, // 6009
    #[msg("Token-2022 confidential transfer mints are not supported")]
    MintConfidentialTransfer, // 6010
    #[msg("Token-2022 mints whose new accounts start frozen are not supported")]
    MintDefaultAccountStateFrozen, // 6011
    #[msg("Token-2022 non-transferable mints are not supported")]
    MintNonTransferable, // 6012
    #[msg("Token-2022 mints with a permanent delegate are not supported")]
    MintPermanentDelegate, // 6013
    #[msg("Token-2022 mints with a transfer hook are not supported")]
    MintTransferHook, // 6014
    #[msg("Token-2022 confidential transfer fee mints are not supported")]
    MintConfidentialTransferFee, // 6015
    #[msg("Token-2022 confidential mint and burn is not supported")]
    MintConfidentialMintBurn, // 6016
    #[msg("Token-2022 pausable mints are not supported")]
    MintPausable, // 6017
    #[msg("Token-2022 mints with permissioned burn are not supported")]
    MintPermissionedBurn, // 6018
    #[msg("Token-2022 mint has an extension Safelock does not accept")]
    MintUnknownExtension, // 6019
    #[msg("Vault did not receive the exact amount sent")]
    AmountMismatch, // 6020
}

// ---------- Token-2022 mint policy (default deny) ----------
//
// Classic SPL Token mints pass unchanged. A Token-2022 mint is accepted only if every extension on it is on the allow
// list below. Layout (spl-token-2022): bytes 0..82 base mint, 82..165 padding, byte 165 account type (1 = mint), then
// TLV entries from byte 166: u16 type, u16 length, value. A Token-2022 mint with no extensions is exactly 82 bytes.
// Mirrored in the web app: src/lib/safelock/token2022.ts.
mod mint_policy {
    use super::SafelockError;
    use anchor_lang::prelude::*;

    const BASE_MINT_LEN: usize = 82;
    const ACCOUNT_TYPE_OFFSET: usize = 165;
    const TLV_START: usize = 166;
    const ACCOUNT_TYPE_MINT: u8 = 1;
    const ACCOUNT_STATE_FROZEN: u8 = 2;

    // spl-token-2022 ExtensionType values.
    const UNINITIALIZED: u16 = 0;
    const TRANSFER_FEE_CONFIG: u16 = 1;
    const TRANSFER_FEE_AMOUNT: u16 = 2;
    const MINT_CLOSE_AUTHORITY: u16 = 3;
    const CONFIDENTIAL_TRANSFER_MINT: u16 = 4;
    const CONFIDENTIAL_TRANSFER_ACCOUNT: u16 = 5;
    const DEFAULT_ACCOUNT_STATE: u16 = 6;
    const IMMUTABLE_OWNER: u16 = 7;
    const MEMO_TRANSFER: u16 = 8;
    const NON_TRANSFERABLE: u16 = 9;
    const INTEREST_BEARING_CONFIG: u16 = 10;
    const CPI_GUARD: u16 = 11;
    const PERMANENT_DELEGATE: u16 = 12;
    const NON_TRANSFERABLE_ACCOUNT: u16 = 13;
    const TRANSFER_HOOK: u16 = 14;
    const TRANSFER_HOOK_ACCOUNT: u16 = 15;
    const CONFIDENTIAL_TRANSFER_FEE_CONFIG: u16 = 16;
    const CONFIDENTIAL_TRANSFER_FEE_AMOUNT: u16 = 17;
    const METADATA_POINTER: u16 = 18;
    const TOKEN_METADATA: u16 = 19;
    const GROUP_POINTER: u16 = 20;
    const TOKEN_GROUP: u16 = 21;
    const GROUP_MEMBER_POINTER: u16 = 22;
    const TOKEN_GROUP_MEMBER: u16 = 23;
    const CONFIDENTIAL_MINT_BURN: u16 = 24;
    const SCALED_UI_AMOUNT: u16 = 25;
    const PAUSABLE: u16 = 26;
    const PAUSABLE_ACCOUNT: u16 = 27;
    const PERMISSIONED_BURN: u16 = 28;

    pub fn check_mint(mint: &AccountInfo) -> Result<()> {
        if mint.owner == &anchor_spl::token::ID {
            return Ok(()); // classic SPL Token: no extensions exist, behaviour unchanged
        }
        require_keys_eq!(*mint.owner, anchor_spl::token_2022::ID, SafelockError::UnsupportedTokenProgram);
        let data = mint.try_borrow_data()?;
        check_token2022_mint(&data).map_err(|e| error!(e))
    }

    pub(crate) fn check_token2022_mint(data: &[u8]) -> core::result::Result<(), SafelockError> {
        if data.len() < BASE_MINT_LEN {
            return Err(SafelockError::MalformedMint);
        }
        if data.len() == BASE_MINT_LEN {
            return Ok(());
        }
        if data.len() < TLV_START || data[ACCOUNT_TYPE_OFFSET] != ACCOUNT_TYPE_MINT {
            return Err(SafelockError::MalformedMint);
        }
        let mut i = TLV_START;
        while i + 4 <= data.len() {
            let ext_type = u16::from_le_bytes([data[i], data[i + 1]]);
            let len = u16::from_le_bytes([data[i + 2], data[i + 3]]) as usize;
            if ext_type == UNINITIALIZED {
                break; // rest of the buffer is unused space
            }
            let start = i + 4;
            let end = start.checked_add(len).ok_or(SafelockError::MalformedMint)?;
            if end > data.len() {
                return Err(SafelockError::MalformedMint);
            }
            check_extension(ext_type, &data[start..end])?;
            i = end;
        }
        Ok(())
    }

    fn check_extension(ext_type: u16, value: &[u8]) -> core::result::Result<(), SafelockError> {
        match ext_type {
            // Allowed: data only.
            METADATA_POINTER | TOKEN_METADATA | GROUP_POINTER | TOKEN_GROUP | GROUP_MEMBER_POINTER | TOKEN_GROUP_MEMBER => Ok(()),
            // Allowed: a mint can only be closed at zero supply, impossible while tokens sit in a vault.
            MINT_CLOSE_AUTHORITY => Ok(()),
            // Allowed: change only the UI amount; raw amounts stored and moved are unchanged.
            INTEREST_BEARING_CONFIG | SCALED_UI_AMOUNT => Ok(()),
            DEFAULT_ACCOUNT_STATE => match value.first() {
                Some(&ACCOUNT_STATE_FROZEN) => Err(SafelockError::MintDefaultAccountStateFrozen),
                Some(_) => Ok(()),
                None => Err(SafelockError::MalformedMint),
            },
            TRANSFER_FEE_CONFIG => Err(SafelockError::MintTransferFee),
            CONFIDENTIAL_TRANSFER_MINT => Err(SafelockError::MintConfidentialTransfer),
            NON_TRANSFERABLE => Err(SafelockError::MintNonTransferable),
            PERMANENT_DELEGATE => Err(SafelockError::MintPermanentDelegate),
            TRANSFER_HOOK => Err(SafelockError::MintTransferHook),
            CONFIDENTIAL_TRANSFER_FEE_CONFIG => Err(SafelockError::MintConfidentialTransferFee),
            CONFIDENTIAL_MINT_BURN => Err(SafelockError::MintConfidentialMintBurn),
            PAUSABLE => Err(SafelockError::MintPausable),
            PERMISSIONED_BURN => Err(SafelockError::MintPermissionedBurn),
            TRANSFER_FEE_AMOUNT | CONFIDENTIAL_TRANSFER_ACCOUNT | IMMUTABLE_OWNER | MEMO_TRANSFER | CPI_GUARD
            | NON_TRANSFERABLE_ACCOUNT | TRANSFER_HOOK_ACCOUNT | CONFIDENTIAL_TRANSFER_FEE_AMOUNT | PAUSABLE_ACCOUNT => {
                msg!("Rejected Token-2022 account extension {} on a mint", ext_type);
                Err(SafelockError::MintUnknownExtension)
            }
            other => {
                msg!("Rejected Token-2022 extension type {}", other);
                Err(SafelockError::MintUnknownExtension)
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn mint_with(exts: &[(u16, &[u8])]) -> Vec<u8> {
            let mut d = vec![0u8; TLV_START];
            d[44] = 6;
            d[45] = 1;
            d[ACCOUNT_TYPE_OFFSET] = ACCOUNT_TYPE_MINT;
            for (t, v) in exts {
                d.extend_from_slice(&t.to_le_bytes());
                d.extend_from_slice(&(v.len() as u16).to_le_bytes());
                d.extend_from_slice(v);
            }
            d
        }

        #[test]
        fn plain_and_allowed() {
            assert!(check_token2022_mint(&[0u8; BASE_MINT_LEN]).is_ok());
            for t in [METADATA_POINTER, TOKEN_METADATA, GROUP_POINTER, TOKEN_GROUP, GROUP_MEMBER_POINTER, TOKEN_GROUP_MEMBER, MINT_CLOSE_AUTHORITY, INTEREST_BEARING_CONFIG, SCALED_UI_AMOUNT] {
                assert!(check_token2022_mint(&mint_with(&[(t, &[0u8; 8])])).is_ok(), "type {t}");
            }
            assert!(check_token2022_mint(&mint_with(&[(DEFAULT_ACCOUNT_STATE, &[1])])).is_ok());
        }

        #[test]
        fn rejected() {
            let cases: [(u16, &[u8], SafelockError); 13] = [
                (TRANSFER_FEE_CONFIG, &[0; 8], SafelockError::MintTransferFee),
                (CONFIDENTIAL_TRANSFER_MINT, &[0; 8], SafelockError::MintConfidentialTransfer),
                (DEFAULT_ACCOUNT_STATE, &[ACCOUNT_STATE_FROZEN], SafelockError::MintDefaultAccountStateFrozen),
                (NON_TRANSFERABLE, &[], SafelockError::MintNonTransferable),
                (PERMANENT_DELEGATE, &[0; 32], SafelockError::MintPermanentDelegate),
                (TRANSFER_HOOK, &[0; 64], SafelockError::MintTransferHook),
                (CONFIDENTIAL_TRANSFER_FEE_CONFIG, &[0; 8], SafelockError::MintConfidentialTransferFee),
                (CONFIDENTIAL_MINT_BURN, &[0; 8], SafelockError::MintConfidentialMintBurn),
                (PAUSABLE, &[0; 33], SafelockError::MintPausable),
                (PERMISSIONED_BURN, &[0; 32], SafelockError::MintPermissionedBurn),
                (IMMUTABLE_OWNER, &[], SafelockError::MintUnknownExtension),
                (999, &[0; 4], SafelockError::MintUnknownExtension),
                (DEFAULT_ACCOUNT_STATE, &[], SafelockError::MalformedMint),
            ];
            for (t, v, want) in cases {
                let got = check_token2022_mint(&mint_with(&[(METADATA_POINTER, &[0; 64]), (t, v)])).unwrap_err();
                assert_eq!(got as u32, want as u32, "type {t}");
            }
        }

        #[test]
        fn malformed() {
            assert_eq!(check_token2022_mint(&[0u8; 40]).unwrap_err() as u32, SafelockError::MalformedMint as u32);
            let mut d = mint_with(&[(METADATA_POINTER, &[0; 64])]);
            d.truncate(180);
            assert_eq!(check_token2022_mint(&d).unwrap_err() as u32, SafelockError::MalformedMint as u32);
            let mut d = mint_with(&[]);
            d[ACCOUNT_TYPE_OFFSET] = 2;
            d.push(0);
            assert_eq!(check_token2022_mint(&d).unwrap_err() as u32, SafelockError::MalformedMint as u32);
        }
    }
}

