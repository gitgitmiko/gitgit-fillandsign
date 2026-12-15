FROM node:24-alpine AS web
WORKDIR /web
COPY frontend/package.json frontend/package-lock.json ./
RUN npm ci
COPY frontend/ ./
RUN npm run build

FROM rust:1-slim AS api
WORKDIR /app
COPY backend/ ./
RUN cargo build --release && mkdir /data

FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=api /app/target/release/fillandsign /fillandsign
COPY --from=web /web/dist /static
COPY --from=api --chown=nonroot:nonroot /data /data
ENV STATIC_DIR=/static DB_PATH=/data/fillandsign.db BIND=0.0.0.0:8080
EXPOSE 8080
ENTRYPOINT ["/fillandsign"]
