# Settle an HTTP 402 request

For instructions or a dry run, explain the steps without running them.
Before spending, check that the user authorized this request and amount.
If the request changed, inspect the replacement and confirm that the
authorization still covers it.

1. Inspect the current `X-Cashu` request with `cocod x-cashu parse REQUEST`.
   Check the amount and mint requirements.
2. With authorization, run `cocod x-cashu handle REQUEST` once. This can
   spend funds and returns a payment token.
3. Retry the original request with that token in the `X-Cashu` header.
   Keep the token out of chat and logs.
