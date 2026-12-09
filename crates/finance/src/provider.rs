use async_trait::async_trait;
use tokio_util::sync::CancellationToken;

use crate::fmp::error::DataError;
use crate::models::{
    AnalystEstimateRow, BalanceSheetRow, Candle, CashFlowRow, CompanyProfile, EarningsTranscript,
    FinancialRatiosRow, FinancialStatements, HistoricalPriceRequest, IncomeStatementRow,
    KeyMetricsRow, ProviderCapabilities, Quote, RevenueSegmentItem, ScreenerFilter, ScreenerResult,
    StatementRequest, StockNewsItem, Symbol, SymbolSearchHit,
};

/// 金融数据源统一抽象 Trait，预留多供应商扩展边界（MVP 唯一实现为 FMP + Mock）。
#[async_trait]
pub trait FinancialDataProvider: Send + Sync {
    fn capabilities(&self) -> ProviderCapabilities;

    async fn search(
        &self,
        query: &str,
        cancel: CancellationToken,
    ) -> Result<Vec<SymbolSearchHit>, DataError>;

    async fn quote(&self, symbol: &Symbol, cancel: CancellationToken) -> Result<Quote, DataError>;

    async fn company_profile(
        &self,
        symbol: &Symbol,
        cancel: CancellationToken,
    ) -> Result<CompanyProfile, DataError>;

    async fn historical_prices(
        &self,
        request: HistoricalPriceRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<Candle>, DataError>;

    async fn income_statements(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<IncomeStatementRow>, DataError>;

    async fn balance_sheets(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<BalanceSheetRow>, DataError>;

    async fn cash_flows(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<CashFlowRow>, DataError>;

    async fn key_metrics(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<KeyMetricsRow>, DataError>;

    async fn financial_ratios(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<Vec<FinancialRatiosRow>, DataError>;

    async fn financial_statements(
        &self,
        request: StatementRequest,
        cancel: CancellationToken,
    ) -> Result<FinancialStatements, DataError>;

    async fn screen_stocks(
        &self,
        filter: ScreenerFilter,
        cancel: CancellationToken,
    ) -> Result<Vec<ScreenerResult>, DataError>;

    async fn analyst_estimates(
        &self,
        symbol: &Symbol,
        limit: usize,
        cancel: CancellationToken,
    ) -> Result<Vec<AnalystEstimateRow>, DataError>;

    async fn stock_news(
        &self,
        symbol: &Symbol,
        limit: usize,
        cancel: CancellationToken,
    ) -> Result<Vec<StockNewsItem>, DataError>;

    async fn revenue_segmentation(
        &self,
        symbol: &Symbol,
        cancel: CancellationToken,
    ) -> Result<Vec<RevenueSegmentItem>, DataError>;

    async fn earning_call_transcript(
        &self,
        symbol: &Symbol,
        year: i32,
        quarter: i32,
        cancel: CancellationToken,
    ) -> Result<Option<EarningsTranscript>, DataError>;
}
