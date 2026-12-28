FROM oven/bun:1
WORKDIR /app
COPY package.json bun.lock ./
RUN bun install --frozen-lockfile --production
COPY src ./src
# The volume's mount path.
ENV DATA_DIR=/data
EXPOSE 8080
CMD ["bun", "src/main.ts"]
