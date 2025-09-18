use anchor_lang::prelude::*;
use anchor_spl::token::{self, Token, TokenAccount, Transfer, Mint};

declare_id!("55555555555555555555555555555555");

#[program]
pub mod advanced_amm {
    use super::*;

    pub fn initialize_pool(
        ctx: Context<InitializePool>,
        initial_token_a_amount: u64,
        initial_token_b_amount: u64,
    ) -> Result<()> {
        let pool = &mut ctx.accounts.pool;
        pool.token_a_mint = ctx.accounts.token_a_mint.key();
        pool.token_b_mint = ctx.accounts.token_b_mint.key();
        pool.token_a_vault = ctx.accounts.token_a_vault.key();
        pool.token_b_vault = ctx.accounts.token_b_vault.key();
        pool.fee_rate = 30; // 0.3% fee (30 basis points)
        pool.total_supply = 0;
        pool.authority = ctx.accounts.authority.key();

        // Calculate initial LP token amount using geometric mean
        let lp_amount = (initial_token_a_amount as u128)
            .checked_mul(initial_token_b_amount as u128)
            .unwrap()
            .integer_sqrt() as u64;

        pool.total_supply = lp_amount;

        // Transfer initial tokens to vaults
        transfer_tokens_to_vault(
            &ctx.accounts.token_a_vault,
            &ctx.accounts.user_token_a_account,
            &ctx.accounts.authority,
            &ctx.accounts.token_program,
            initial_token_a_amount,
        )?;

        transfer_tokens_to_vault(
            &ctx.accounts.token_b_vault,
            &ctx.accounts.user_token_b_account,
            &ctx.accounts.authority,
            &ctx.accounts.token_program,
            initial_token_b_amount,
        )?;

        Ok(())
    }

    pub fn add_liquidity(
        ctx: Context<AddLiquidity>,
        token_a_amount: u64,
        token_b_amount: u64,
    ) -> Result<()> {
        let pool = &mut ctx.accounts.pool;
        
        // Calculate LP tokens to mint
        let lp_tokens = if pool.total_supply == 0 {
            (token_a_amount as u128)
                .checked_mul(token_b_amount as u128)
                .unwrap()
                .integer_sqrt() as u64
        } else {
            let token_a_ratio = (token_a_amount as u128)
                .checked_mul(pool.total_supply as u128)
                .unwrap()
                .checked_div(get_token_balance(&ctx.accounts.token_a_vault)? as u128)
                .unwrap() as u64;
            
            let token_b_ratio = (token_b_amount as u128)
                .checked_mul(pool.total_supply as u128)
                .unwrap()
                .checked_div(get_token_balance(&ctx.accounts.token_b_vault)? as u128)
                .unwrap() as u64;

            std::cmp::min(token_a_ratio, token_b_ratio)
        };

        // Transfer tokens to vaults
        transfer_tokens_to_vault(
            &ctx.accounts.token_a_vault,
            &ctx.accounts.user_token_a_account,
            &ctx.accounts.user,
            &ctx.accounts.token_program,
            token_a_amount,
        )?;

        transfer_tokens_to_vault(
            &ctx.accounts.token_b_vault,
            &ctx.accounts.user_token_b_account,
            &ctx.accounts.user,
            &ctx.accounts.token_program,
            token_b_amount,
        )?;

        // Mint LP tokens
        pool.total_supply = pool.total_supply.checked_add(lp_tokens).unwrap();

        Ok(())
    }

    pub fn swap(
        ctx: Context<Swap>,
        amount_in: u64,
        minimum_amount_out: u64,
    ) -> Result<()> {
        let pool = &mut ctx.accounts.pool;
        
        // Calculate amount out using constant product formula
        let amount_out = calculate_swap_amount(
            amount_in,
            get_token_balance(&ctx.accounts.token_in_vault)?,
            get_token_balance(&ctx.accounts.token_out_vault)?,
            pool.fee_rate,
        )?;

        require!(amount_out >= minimum_amount_out, ErrorCode::SlippageExceeded);

        // Transfer tokens
        transfer_tokens_to_vault(
            &ctx.accounts.token_in_vault,
            &ctx.accounts.user_token_in_account,
            &ctx.accounts.user,
            &ctx.accounts.token_program,
            amount_in,
        )?;

        transfer_tokens_from_vault(
            &ctx.accounts.token_out_vault,
            &ctx.accounts.user_token_out_account,
            &ctx.accounts.pool,
            &ctx.accounts.token_program,
            amount_out,
        )?;

        Ok(())
    }

    pub fn remove_liquidity(
        ctx: Context<RemoveLiquidity>,
        lp_token_amount: u64,
    ) -> Result<()> {
        let pool = &mut ctx.accounts.pool;
        
        // Calculate token amounts to return
        let token_a_amount = (lp_token_amount as u128)
            .checked_mul(get_token_balance(&ctx.accounts.token_a_vault)? as u128)
            .unwrap()
            .checked_div(pool.total_supply as u128)
            .unwrap() as u64;

        let token_b_amount = (lp_token_amount as u128)
            .checked_mul(get_token_balance(&ctx.accounts.token_b_vault)? as u128)
            .unwrap()
            .checked_div(pool.total_supply as u128)
            .unwrap() as u64;

        // Transfer tokens from vaults
        transfer_tokens_from_vault(
            &ctx.accounts.token_a_vault,
            &ctx.accounts.user_token_a_account,
            &ctx.accounts.pool,
            &ctx.accounts.token_program,
            token_a_amount,
        )?;

        transfer_tokens_from_vault(
            &ctx.accounts.token_b_vault,
            &ctx.accounts.user_token_b_account,
            &ctx.accounts.pool,
            &ctx.accounts.token_program,
            token_b_amount,
        )?;

        // Burn LP tokens
        pool.total_supply = pool.total_supply.checked_sub(lp_token_amount).unwrap();

        Ok(())
    }
}

// Helper functions
fn transfer_tokens_to_vault(
    vault: &AccountInfo,
    user_account: &AccountInfo,
    authority: &Signer,
    token_program: &Program<Token>,
    amount: u64,
) -> Result<()> {
    let cpi_accounts = Transfer {
        from: user_account.to_account_info(),
        to: vault.to_account_info(),
        authority: authority.to_account_info(),
    };
    let cpi_program = token_program.to_account_info();
    let cpi_ctx = CpiContext::new(cpi_program, cpi_accounts);
    token::transfer(cpi_ctx, amount)?;
    Ok(())
}

fn transfer_tokens_from_vault(
    vault: &AccountInfo,
    user_account: &AccountInfo,
    pool: &Account<Pool>,
    token_program: &Program<Token>,
    amount: u64,
) -> Result<()> {
    let seeds = &[
        b"pool",
        pool.token_a_mint.as_ref(),
        pool.token_b_mint.as_ref(),
        &[pool.bump],
    ];
    let signer = &[&seeds[..]];

    let cpi_accounts = Transfer {
        from: vault.to_account_info(),
        to: user_account.to_account_info(),
        authority: pool.to_account_info(),
    };
    let cpi_program = token_program.to_account_info();
    let cpi_ctx = CpiContext::new_with_signer(cpi_program, cpi_accounts, signer);
    token::transfer(cpi_ctx, amount)?;
    Ok(())
}

fn get_token_balance(token_account: &AccountInfo) -> Result<u64> {
    let account_data = token_account.try_borrow_data()?;
    let token_account_data = TokenAccount::try_deserialize(&mut account_data.as_ref())?;
    Ok(token_account_data.amount)
}

fn calculate_swap_amount(
    amount_in: u64,
    reserve_in: u64,
    reserve_out: u64,
    fee_rate: u16,
) -> Result<u64> {
    let amount_in_with_fee = (amount_in as u128)
        .checked_mul((10000 - fee_rate) as u128)
        .unwrap();
    
    let numerator = amount_in_with_fee
        .checked_mul(reserve_out as u128)
        .unwrap();
    
    let denominator = (reserve_in as u128)
        .checked_mul(10000)
        .unwrap()
        .checked_add(amount_in_with_fee)
        .unwrap();

    Ok((numerator.checked_div(denominator).unwrap()) as u64)
}

// Account structs
#[derive(Accounts)]
pub struct InitializePool<'info> {
    #[account(
        init,
        payer = authority,
        space = 8 + 32 + 32 + 32 + 32 + 2 + 8 + 32 + 1,
        seeds = [b"pool", token_a_mint.key().as_ref(), token_b_mint.key().as_ref()],
        bump
    )]
    pub pool: Account<'info, Pool>,
    #[account(mut)]
    pub authority: Signer<'info>,
    pub token_a_mint: Account<'info, Mint>,
    pub token_b_mint: Account<'info, Mint>,
    #[account(mut)]
    pub token_a_vault: Account<'info, TokenAccount>,
    #[account(mut)]
    pub token_b_vault: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_token_a_account: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_token_b_account: Account<'info, TokenAccount>,
    pub token_program: Program<'info, Token>,
    pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct AddLiquidity<'info> {
    #[account(mut, seeds = [b"pool", pool.token_a_mint.as_ref(), pool.token_b_mint.as_ref()], bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut)]
    pub user: Signer<'info>,
    #[account(mut)]
    pub token_a_vault: Account<'info, TokenAccount>,
    #[account(mut)]
    pub token_b_vault: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_token_a_account: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_token_b_account: Account<'info, TokenAccount>,
    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct Swap<'info> {
    #[account(mut, seeds = [b"pool", pool.token_a_mint.as_ref(), pool.token_b_mint.as_ref()], bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut)]
    pub user: Signer<'info>,
    #[account(mut)]
    pub token_in_vault: Account<'info, TokenAccount>,
    #[account(mut)]
    pub token_out_vault: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_token_in_account: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_token_out_account: Account<'info, TokenAccount>,
    pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct RemoveLiquidity<'info> {
    #[account(mut, seeds = [b"pool", pool.token_a_mint.as_ref(), pool.token_b_mint.as_ref()], bump)]
    pub pool: Account<'info, Pool>,
    #[account(mut)]
    pub user: Signer<'info>,
    #[account(mut)]
    pub token_a_vault: Account<'info, TokenAccount>,
    #[account(mut)]
    pub token_b_vault: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_token_a_account: Account<'info, TokenAccount>,
    #[account(mut)]
    pub user_token_b_account: Account<'info, TokenAccount>,
    pub token_program: Program<'info, Token>,
}

#[account]
pub struct Pool {
    pub token_a_mint: Pubkey,
    pub token_b_mint: Pubkey,
    pub token_a_vault: Pubkey,
    pub token_b_vault: Pubkey,
    pub fee_rate: u16, // basis points
    pub total_supply: u64,
    pub authority: Pubkey,
    pub bump: u8,
}

#[error_code]
pub enum ErrorCode {
    #[msg("Slippage tolerance exceeded")]
    SlippageExceeded,
    #[msg("Insufficient liquidity")]
    InsufficientLiquidity,
    #[msg("Invalid token pair")]
    InvalidTokenPair,
}
