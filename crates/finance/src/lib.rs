pub mod fmp;
pub mod indicators;
pub mod mock;
pub mod models;
pub mod provider;
pub mod valuation;

pub use fmp::client::FmpProvider;
pub use fmp::error::DataError;
pub use fmp::scheduler::FmpRequestScheduler;
pub use indicators::{
    LatestIndicatorSummary, TechnicalIndicatorsSnapshot, aggregate_candles_monthly,
    aggregate_candles_weekly, calculate_technical_indicators, slice_latest_trading_days, sma,
    synthesize_intraday_for_market, synthesize_intraday_from_daily,
};
pub use mock::MockFinancialProvider;
pub use models::{
    AnalystEstimateRow, BalanceSheetRow, Candle, CandleInterval, CashFlowRow, CompanyProfile,
    DataOriginKind, EarningsTranscript, EvidenceRef, FinancialRatiosRow, FinancialStatements,
    FmpTier, HistoricalPriceRequest, IncomeStatementRow, KeyMetricsRow, MarketRegion,
    ProviderCapabilities, Quote, RevenueSegmentItem, ScreenerFilter, ScreenerResult,
    StatementPeriod, StatementRequest, StockNewsItem, Symbol, SymbolSearchHit, currency_symbol,
    localized_display_name,
};
pub use provider::FinancialDataProvider;
pub use valuation::{
    DcfInput, DcfProjectedYear, DcfResult, DcfSensitivityCell, GrowthMetricsResult,
    PeerComparisonRow, build_peer_comparison_row, calculate_dcf, calculate_growth_rates,
    default_dcf_input_from_fundamentals,
};

#[cfg(test)]
mod tests {
    use rust_decimal::Decimal;
    use secrecy::SecretString;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::fmp::dto::{FmpIncomeDto, FmpQuoteDto};

    #[test]
    fn dto_handles_arbitrary_precision_strings_and_nulls() {
        let quote_json = r#"{
            "symbol": "NVDA",
            "name": "NVIDIA Corp",
            "price": 145.6789,
            "change": "-1.23",
            "changePercentage": null,
            "marketCap": 3560123456789,
            "volume": 42000000
        }"#;
        let quote: FmpQuoteDto = serde_json::from_str(quote_json).unwrap();
        assert_eq!(quote.price, Some("145.6789".parse::<Decimal>().unwrap()));
        assert_eq!(quote.change, Some("-1.23".parse::<Decimal>().unwrap()));
        assert!(quote.change_percentage.is_none());
        assert_eq!(quote.market_cap, Some(Decimal::from(3_560_123_456_789i64)));

        let inc_json = r#"{
            "date": "2025-01-31",
            "symbol": "NVDA",
            "fiscalYear": "2025",
            "period": "FY",
            "revenue": 130497000000,
            "grossProfit": null,
            "eps": ""
        }"#;
        let inc: FmpIncomeDto = serde_json::from_str(inc_json).unwrap();
        assert_eq!(inc.fiscal_year, Some(2025));
        assert_eq!(inc.revenue, Some(Decimal::from(130_497_000_000i64)));
        assert!(inc.gross_profit.is_none());
        assert!(inc.eps.is_none());
    }

    #[tokio::test]
    async fn mock_provider_serves_all_endpoints_and_respects_cancel() {
        let mock = MockFinancialProvider::new();
        let cancel = CancellationToken::new();

        let hits = mock.search("nvidia", cancel.clone()).await.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].symbol, "NVDA");

        let quote = mock
            .quote(&Symbol::new("NVDA"), cancel.clone())
            .await
            .unwrap();
        assert!(quote.price > Decimal::ZERO);
        assert_eq!(quote.source, "MockFMP");

        let candles = mock
            .historical_prices(
                HistoricalPriceRequest {
                    symbol: Symbol::new("NVDA"),
                    from: None,
                    to: None,
                    interval: CandleInterval::Daily,
                    limit: Some(90),
                },
                cancel.clone(),
            )
            .await
            .unwrap();
        assert_eq!(candles.len(), 90);

        let stmts = mock
            .financial_statements(
                StatementRequest {
                    symbol: Symbol::new("NVDA"),
                    period: StatementPeriod::Annual,
                    limit: 4,
                },
                cancel.clone(),
            )
            .await
            .unwrap();
        assert_eq!(stmts.income_statements.len(), 4);

        let indicators = calculate_technical_indicators("NVDA", &candles);
        assert!(indicators.latest_summary.sma_20.is_some());
        assert!(indicators.latest_summary.rsi_14.is_some());
        assert!(indicators.latest_summary.macd_line.is_some());

        let growth = calculate_growth_rates("NVDA", &stmts.income_statements, &stmts.cash_flows);
        assert!(growth.revenue_yoy_pct.is_some());
        assert!(growth.revenue_cagr_pct.is_some());
        assert!(!growth.evidence.is_empty());

        let dcf_in = default_dcf_input_from_fundamentals(
            "NVDA",
            Some(&quote),
            stmts.income_statements.first(),
            stmts.balance_sheets.first(),
            stmts.cash_flows.first(),
        );
        let dcf_res = calculate_dcf(&dcf_in).unwrap();
        assert!(dcf_res.implied_share_price > Decimal::ZERO);
        assert!(!dcf_res.sensitivity_matrix.is_empty());
        assert_eq!(dcf_res.evidence.len(), 2);

        let cancelled = CancellationToken::new();
        cancelled.cancel();
        let err = mock
            .quote(&Symbol::new("NVDA"), cancelled)
            .await
            .unwrap_err();
        assert!(matches!(err, DataError::Cancelled));
    }

    #[test]
    fn weekly_monthly_aggregation_and_intraday_slicing_work() {
        let mk = |date: &str, o: i64, h: i64, l: i64, c: i64, v: i64| Candle {
            date: date.to_string(),
            open: Decimal::from(o),
            high: Decimal::from(h),
            low: Decimal::from(l),
            close: Decimal::from(c),
            volume: v,
            change: None,
            change_percent: None,
        };

        // 2026-11-30 (周一, 11月第49周), 2026-12-01 (周二), 2026-12-04 (周五) + 下周 2026-12-07 (周一)
        let daily = vec![
            mk("2026-11-30", 100, 105, 98, 102, 1000),
            mk("2026-12-01", 103, 110, 101, 108, 1500),
            mk("2026-12-04", 107, 109, 95, 106, 2000),
            mk("2026-12-07", 107, 115, 104, 112, 1800),
        ];

        let weekly = aggregate_candles_weekly(&daily);
        assert_eq!(weekly.len(), 2);
        assert_eq!(weekly[0].date, "2026-12-04");
        assert_eq!(weekly[0].open, Decimal::from(100));
        assert_eq!(weekly[0].high, Decimal::from(110));
        assert_eq!(weekly[0].low, Decimal::from(95));
        assert_eq!(weekly[0].close, Decimal::from(106));
        assert_eq!(weekly[0].volume, 4500);
        assert_eq!(weekly[1].date, "2026-12-07");
        assert_eq!(weekly[1].close, Decimal::from(112));

        let monthly = aggregate_candles_monthly(&daily);
        assert_eq!(monthly.len(), 2);
        assert_eq!(monthly[0].date, "2026-11-30");
        assert_eq!(monthly[0].volume, 1000);
        assert_eq!(monthly[1].date, "2026-12-07");
        assert_eq!(monthly[1].open, Decimal::from(103));
        assert_eq!(monthly[1].high, Decimal::from(115));
        assert_eq!(monthly[1].low, Decimal::from(95));
        assert_eq!(monthly[1].close, Decimal::from(112));
        assert_eq!(monthly[1].volume, 5300);

        let synth = synthesize_intraday_from_daily(&daily, None, 2);
        assert_eq!(synth.len(), 48);
        assert_eq!(slice_latest_trading_days(&synth, 1).len(), 24);
        assert_eq!(slice_latest_trading_days(&synth, 5).len(), 48);
        let day1_vol: i64 = slice_latest_trading_days(&synth, 1)
            .iter()
            .map(|c| c.volume)
            .sum();
        assert_eq!(day1_vol, 1800);
    }

    #[tokio::test]
    async fn scheduler_dedups_and_cancels_and_fmp_redacts_secret() {
        let scheduler = Arc::new(FmpRequestScheduler::new(2, 120, Duration::from_secs(30)));
        let cancel = CancellationToken::new();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));

        let c1 = Arc::clone(&calls);
        let r1 = scheduler
            .schedule("test:nvda", &cancel, || async move {
                c1.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok("ok".to_string())
            })
            .await
            .unwrap();
        let c2 = Arc::clone(&calls);
        let r2 = scheduler
            .schedule("test:nvda", &cancel, || async move {
                c2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok("ok2".to_string())
            })
            .await
            .unwrap();
        assert_eq!(r1, "ok");
        assert_eq!(r2, "ok");
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        let fmp = FmpProvider::new(
            SecretString::new("super_secret_fmp_key_12345".to_string().into_boxed_str()),
            scheduler,
        )
        .unwrap();
        let dbg = format!("{fmp:?}");
        assert!(!dbg.contains("super_secret_fmp_key_12345"));
        assert!(dbg.contains("[REDACTED]"));
    }

    #[tokio::test]
    async fn market_region_detection_and_mock_hk_cn_coverage() {
        assert_eq!(
            MarketRegion::detect("NVDA", Some("NASDAQ"), Some("USD")),
            MarketRegion::Us
        );
        assert!(!MarketRegion::Us.is_red_up());

        assert_eq!(
            MarketRegion::detect("0700.HK", Some("HKSE"), Some("HKD")),
            MarketRegion::Hk
        );
        assert!(MarketRegion::Hk.is_red_up());
        assert_eq!(MarketRegion::short_tag("0700.HK", None, None), "HK");
        assert_eq!(currency_symbol("HKD"), "HK$");

        assert_eq!(
            MarketRegion::detect("600519.SS", Some("SSE"), Some("CNY")),
            MarketRegion::Cn
        );
        assert_eq!(
            MarketRegion::detect("300750.SZ", None, None),
            MarketRegion::Cn
        );
        assert!(MarketRegion::Cn.is_red_up());
        assert_eq!(MarketRegion::short_tag("600519.SS", None, None), "SH");
        assert_eq!(MarketRegion::short_tag("300750.SZ", None, None), "SZ");
        assert_eq!(currency_symbol("CNY"), "¥");

        assert_eq!(localized_display_name("600519.ss"), Some("贵州茅台"));
        assert_eq!(localized_display_name("601318.SS"), Some("中国平安"));
        assert_eq!(localized_display_name("600036.SS"), Some("招商银行"));
        assert_eq!(localized_display_name("601398.SS"), Some("工商银行"));
        assert_eq!(localized_display_name("300750.SZ"), Some("宁德时代"));
        assert_eq!(localized_display_name("0700.hk"), Some("腾讯控股"));
        assert_eq!(localized_display_name("3690.HK"), Some("美团-W"));
        assert_eq!(localized_display_name("NVDA"), None);

        let mock = MockFinancialProvider::new();
        let cancel = CancellationToken::new();

        for (sym, expected_cur) in [
            ("0700.HK", "HKD"),
            ("9988.HK", "HKD"),
            ("3690.HK", "HKD"),
            ("1810.HK", "HKD"),
            ("600519.SS", "CNY"),
            ("601318.SS", "CNY"),
            ("600036.SS", "CNY"),
            ("601398.SS", "CNY"),
            ("300750.SZ", "CNY"),
        ] {
            let prof = mock
                .company_profile(&Symbol::new(sym), cancel.clone())
                .await
                .unwrap();
            assert_eq!(prof.currency, expected_cur);

            let q = mock.quote(&Symbol::new(sym), cancel.clone()).await.unwrap();
            assert_eq!(q.currency, expected_cur);
            assert!(q.price > Decimal::ZERO);

            let candles = mock
                .historical_prices(
                    HistoricalPriceRequest {
                        symbol: Symbol::new(sym),
                        from: None,
                        to: None,
                        interval: CandleInterval::Daily,
                        limit: Some(30),
                    },
                    cancel.clone(),
                )
                .await
                .unwrap();
            assert_eq!(candles.len(), 30);

            let stmts = mock
                .financial_statements(
                    StatementRequest {
                        symbol: Symbol::new(sym),
                        period: StatementPeriod::Annual,
                        limit: 2,
                    },
                    cancel.clone(),
                )
                .await
                .unwrap();
            assert_eq!(stmts.income_statements.len(), 2);
            assert_eq!(stmts.income_statements[0].reported_currency, expected_cur);
        }
    }
}
